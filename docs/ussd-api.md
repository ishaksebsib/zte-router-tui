# USSD API

How to send a USSD code, receive the reply, and answer a menu through the router. Nothing here depends on
the mobile operator: the code is whatever the user types.

Tested on firmware `U30Pro_GEN_MEASV1.0.0B07`. Transport, login and the `AD` token are in [router-api.md](router-api.md).

| Part | Status |
|---|---|
| Send, poll, receive, decode, cancel | Tested live |
| Reply to a menu (`ussd_reply`) | Tested live. **Longer answers are lost**, see step 4 |

## Overview

```text
login -> ussd_send -> poll ussd_write_flag -> read ussd_data_info -> show text
                            ^                                          |
                            +---------- ussd_reply <--- user input ----+
                                                                       |
                                                 ussd_cancel <--- user closes
```

There is one USSD session per router. Run one request at a time.

## 1. Send

`POST /goform/goform_set_cmd_process`, form-encoded:

| Parameter | Value |
|---|---|
| `isTest` | `false` |
| `goformId` | `USSD_PROCESS` |
| `USSD_operator` | `ussd_send` |
| `USSD_send_number` | the code in plain text, for example `*#43#` |
| `notCallback` | `true` |
| `AD` | write token, computed for each request |

Form-encode the code once (`#` becomes `%23`). Do not encrypt it or convert it to hex or Base64.
`USSD_operator` is the action name and has nothing to do with the mobile operator.

`{"result":"success"}` means the router accepted the request, not that the network answered.
An empty body means the request was refused and **nothing was sent**: the login expired, or `AD` is missing or wrong.
Do not start polling, because the flag and text still belong to the previous request. See "Session expiry" in
[router-api.md](router-api.md).

## 2. Poll

`GET /goform/goform_get_cmd_process?isTest=false&cmd=ussd_write_flag`, for example every 500 ms.

The value can be a JSON number (`{"ussd_write_flag":15}`); accept strings too.

| Flag | Meaning | Client action | Seen live |
|---|---|---|---|
| `15` | Waiting | Keep polling | yes |
| `16` | Reply ready, **or the 12 s timer** | Read the data, then apply the checks below | yes |
| `4` | Failed (the web UI says "timeout") | Stop and show an error | yes |
| `13` | Cancelled | Stop | yes |
| `1` | No service | Stop | yes |
| `2` | Ended by the network | Stop | no |
| `3`, `unknown` | Timeout | Stop | no |
| `10` | Retry | Stop and let the user retry | no |
| `41` | Operation not supported | Stop | no |
| `99` | USSD not supported | Stop | no |

Real replies took 2-3 s, once 6 s; menu answers about 1 s. Rejected codes gave `4` in 1-3 s.

On LTE the router moves to 3G for the request and returns by itself when the session is over. Do not change the
network mode: with 3G only and data off, codes failed with `1`.

## 3. Receive

`GET /goform/goform_get_cmd_process?isTest=false&cmd=ussd_data_info`

```json
{"ussd_action":0,"ussd_dcs":"72","ussd_data":"00430061006C006C002000770061..."}
```

| Field | Meaning |
|---|---|
| `ussd_data` | Reply text, encoded according to `ussd_dcs` |
| `ussd_dcs` | Data coding scheme, a decimal string |
| `ussd_action` | `0`: finished, no answer expected (seen live). `1`: the network expects an answer (seen live) |

With no data, this read returns **HTTP 500**. Treat that as "no data", and never batch it with other fields.

**Decoding:** when `(ussd_dcs & 0x0c) == 8`, `ussd_data` is UTF-16BE in hex. `72` matches. No other value has been
seen; as a fallback, show the raw string. Replies can contain line breaks, so keep them.

## 4. Reply to a menu

The same POST as sending, with two parameters changed:

| Parameter | Value |
|---|---|
| `USSD_operator` | `ussd_reply` |
| `USSD_reply_number` | the user's answer in plain text, for example `1` |

Omit `USSD_send_number`. Then poll and receive again as in steps 2 and 3. Repeat while `ussd_action` is `1`.

### Longer answers are lost

The router says `success`, but the network never gets the answer, and the old menu stays open:

| Answer | Result |
|---|---|
| `0`, `1`, `8`, `00`, `55`, `99` | Reply in about 1 s |
| `777`, `8888` and other 4 digit answers | Nothing within 25-45 s |
| `777#` | Reply in 1.4 s, but the `#` is part of the answer, so a menu does not accept it |

This matches how Android sorts *dialled* text (`GsmMmiCode.newFromDialString`): text that ends in `#` and text of one or
two characters is USSD, the rest is a phone number. By the same rule `10` to `19` are lost too (not tested). The router
seems to send answers down this path instead of Android's path for USSD answers, which has no such rule.

**Way around it:** put the whole path in one code. `*100#`, then `0`, `1` and `4321`, becomes `*100*0*1*4321#`. Tested live
with a PIN as the last answer.

Not every service follows the whole code. One menu, which seems to come from another system, answered every longer code
with its own first page and ignored the rest. So compare the reply with the earlier menus: if it is one of them, the last
answer was probably not used, and it cannot be sent through the router.

Close the open session first and wait until it is really closed (step 5). Otherwise the code lands in the open menu as an
answer, and on a PIN screen it could count as a wrong PIN.

## 5. Cancel

POST with `USSD_operator=ussd_cancel`. Poll while the flag is `15`; `13` means cancelled.
Send this when the user closes a menu before it ends. It does **not** clear `ussd_data`.

`13` does **not** mean that the network has closed the session. A code sent 13 s later, and once 60 s later, landed in the
old menu as an answer. The sign to wait for is `network_type` going back from 3G to 4G or 5G: every code sent after that
started a new session. It took 19 s to about a minute, and after a lost answer sometimes over 3 minutes. Restarting the
router also closes the session.

## Pitfalls

1. **Old text can look like a new reply.** Neither a new send nor a cancel clears `ussd_data`. Only a failure (`4`)
   was seen to clear it. Do not show `ussd_data` while the flag is `15`.
2. **`16` does not prove there is a reply.** With no answer, the router sets `16` about 12 s after the send anyway.
3. **A timer outlives its request.** After a `4` and a cancel, the first request's timer still set `16` during the next one.

Checks that handle all three:

- Save `ussd_data` before each send or reply.
- `16` with different text: real reply.
- `16` with the same text: a real reply that happens to be identical (checking a balance twice), **unless** the flag
  first came up 11-14 s after this request or the previous one. That is the timer: treat it as "no reply".
- `16` with HTTP 500 from `ussd_data_info`: no reply.

This matters most in menus: acting on an old screen could send the wrong answer. Never send a reply automatically.

## Reference flow

```text
request(action, text):
    before = read_data()                      # none on HTTP 500
    post(action, text)                        # must return "success"
    loop every 500 ms, give up after 30 s:
        flag = read_flag()
        15          -> continue
        16          -> data = read_data()
                       if data is real (checks above): return decode(data)
                       else: return NoReply
        4           -> return Failed
        other       -> return error for that flag

session(code):
    screen = request(ussd_send, code)
    while screen.action == 1:
        answer = ask_user(screen.text)
        if user closes: post(ussd_cancel); return
        if answer is lost (step 4):
            post(ussd_cancel); wait for 4G or 5G; code = code + answers so far + answer
            screen = request(ussd_send, code)
        else:
            screen = request(ussd_reply, answer)
```

## Test code

`*#43#` asks the network for call-waiting status. It is a standard GSM code that only reads a setting, which makes it a
good check of send and receive. It does not open a menu, so it cannot test replies.

If `*#43#` works but another code gives `4`, the SIM or network is probably rejecting that code. Data-only SIMs can do this.

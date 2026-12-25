# ZTE U30 Pro HTTP API: verified notes

Tested live on 2026-12-23 against hardware `U30ProHW1.0`, firmware `U30Pro_GEN_MEASV1.0.0B07`
(`cr_version` `MU5358_GEN_MEASV1.0.0B07`). The full command list, read from the web UI's JavaScript
and mostly untested, is in [api-catalogue.md](api-catalogue.md).

No password, IMSI, phone number or MAC address belongs in this file.

## Transport

| | |
|---|---|
| Read | `GET /goform/goform_get_cmd_process?isTest=false&cmd=<name>` |
| Read several | add `multi_data=1` and use `cmd=a,b,c` |
| Write | `POST /goform/goform_set_cmd_process`, form-encoded, with `goformId=<ID>` |
| Required header | `Referer: http://192.168.0.1/index.html` |
| Session | `JSESSIONID` cookie, path `/goform` |

- Without `Referer`, the reply is `{"Error":"none secure connection"}`.
- Unknown fields return `""` or `{}` with HTTP 200, not an error.
- Response keys can differ from the request: `lte_rsrp` returns `network_lte_rsrp`, and `msisdn` returns `sim_msisdn`.
- Value types vary: `signalbar` is a number, `battery_value` is a string. Accept both.
- **One null field makes a whole `multi_data` request fail with HTTP 500.** `ussd_data_info` does this when
  there is no reply. Never batch it with other fields.
- Speeds (`flux_realtime_rx_thrpt`, `flux_realtime_tx_thrpt`, bytes per second) are measured between reads. The first
  read, or several at the same moment, give 0. Polling once a second gives correct values.
- Always 0 or empty on this firmware: `flux_realtime_rx_bytes` and `flux_realtime_tx_bytes` (session data, even after
  hours), `user_ip_addr`, and per-client speeds in `station_list`.
- 687 single reads at 6 in parallel took 3.5 s, so polling is cheap.

## Login

`H(x)` is SHA-256 as **uppercase** hex.

1. Read `LD`.
2. `password = H(H(plain_password) + LD)`
3. POST `goformId=LOGIN&isTest=false&password=...`, keeping the cookie.

`{"result":0}` is success (seen live). From the JS: `4` is also success, `1` is failed, `2` is duplicate user,
`3` is wrong password, and `5` is a separate failure state. The UI allows 5 attempts, and `psw_fail_num_str` read `5` with
no failures. `login_lock_time` is the lock timer. Do not retry a failed login automatically.

`loginfo` is `ok` when logged in. It also read `ok`, and SMS and client lists were readable, from requests with
**no cookie** before this client had logged in. Another session on the same computer may explain that; not determined.

### Session expiry (seen live)

The login expires without warning; the exact lifetime is not measured. Afterwards:

- `loginfo` reads `no`.
- Writes return an **empty body**, the same as a wrong `AD`.
- Some reads still work, including `ussd_write_flag` and `ussd_data_info`, so a working read does not prove the session is valid.

On an empty write response, read `loginfo`. If it is not `ok`, log in once, repeat the key exchange below (the web UI does
this after every login), then retry the write once. If login fails, stop and ask the user, because attempts are limited.

## Write token (`AD`)

Every write except `LOGIN` needs it:

```text
RD = read "RD"        (equal to the JSESSIONID value)
AD = H(H(wa_inner_version + cr_version) + RD)
```

A missing or wrong `AD` gives an **empty body**, not a JSON error. Success is `{"result":"success"}`, which means
"accepted", not "finished".

## Encrypted fields

IMSI, ICCID, MSISDN, and SMS numbers and bodies are encrypted. After login:

1. Read `web_crt_get`. `result` is an RSA public key in PEM form without line breaks.
2. Generate 32 random bytes and hex-encode them (64 characters).
3. RSA PKCS#1 v1.5 encrypt **the hex string**, then Base64 it.
4. POST `goformId=web_http_enstr_set&web_enstr=<base64>` with `AD`.

Values are then `base64(iv[12] || tag[16] || ciphertext)`, AES-256-GCM using the 32 raw bytes.
After decryption, SMS numbers and bodies are Base64 once more.

## Useful status fields

| Purpose | Fields (live example) |
|---|---|
| Battery | `battery_value` (`"53"`), `battery_charging` (`"1"`) |
| Network | `network_type` (`LTE`), `network_provider`, `signalbar` (0-5), `ppp_status` (`ipv4_ipv6_connected`) |
| Operator | `network_rmcc` + `network_rmnc` (country and network code) |
| Radio detail | `network_information` (object: bands, `Lte_snr`, `lte_rsrp`, `lte_rsrq`, `plmn`, cell IDs) |
| Network mode | `net_select` (`WL_AND_5G`) |
| Speed | `realtime_rx_thrpt`, `realtime_tx_thrpt` |
| Monthly usage | `monthly_rx_bytes`, `monthly_tx_bytes`, `monthly_time` |
| Clients | `station_list`, `wifi_access_sta_num` |
| SIM | `modem_main_state` (`modem_init_complete`), `sim_slot`, `pin_status` |
| SMS | `sms_unread_num`, `sms_data_total` (paged) |

SMS list: `cmd=sms_data_total&page=0&data_per_page=50&mem_store=1&tags=10&order_by=order+by+id+desc`

## USSD

Sending codes, receiving replies and answering menus are covered in [ussd-api.md](ussd-api.md).

## Joining another Wi-Fi network

Probably not supported through this API. The UI has the feature switched off, and every upstream Wi-Fi field
(`ap_station_mode`, `EX_wifi_profile`, `EX_APLIST`, `sta_ip_status` and others) read back empty.
The write command `WLAN_SET_STA_CON` exists in shared code but was not tried.

The router's own Wi-Fi can be read: `queryAccessPointInfo` lists chip 0 (off here) and chip 1 (on here), and
`queryWiFiModuleSwitch` gives the master switch.

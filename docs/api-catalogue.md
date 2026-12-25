# ZTE U30 Pro (mu3351) API catalogue

> **Everything here is from JS, not tested live.** It was read from the web UI's static files
> (`js/service.js`, page modules, templates, `i18n/Messages_en.properties`). No `/goform/` request was made
> to check it. Where the code or strings don't give a meaning, the entry says **unknown**.

Line numbers (`L1234`) refer to `service.pretty.js`, a line-split copy of the device's `js/service.js`.

## Legend

| Tag | Meaning |
|---|---|
| **[UI]** | Reached from a page in this device's menu (`js/config/ufi/mu3351/menu.js`), with a control or display in the template |
| **[UI-hidden]** | The page module contains the call, but its template has no control for it, so the stock UI never sends it |
| **[shared]** | Only defined in the shared `service.js`; no page on this device calls it. The firmware may not implement it |
| ⚠️ | Disruptive: drops data or Wi-Fi, changes the network, or reboots |
| 🛑 | Destructive or hard to undo: deletes data, resets, locks |

Value encodings:

| Name here | Helper | Meaning |
|---|---|---|
| plain | – | Sent as is |
| B64 | `Base64.encode` | Base64 of the UTF-8 text |
| AES | `l()` L69 to encrypt, `d()` L77 to decrypt | AES-GCM with the session key: `base64(iv[12] ‖ tag[16] ‖ ciphertext)` |
| AES(B64) | both | Base64 first, then AES |

`d()` returns `""` for empty input, for a blob of 28 bytes or less, and when the tag check fails.
A stale session key therefore looks like empty fields, not like an error.

## Request conventions (L6–L30)

- Read: `GET /goform/goform_get_cmd_process?cmd=...`. For several names, comma-separate them and add `multi_data=1`.
- Write: `POST /goform/goform_set_cmd_process`, form-encoded, with `goformId=...`. `AD` is added to every write except `LOGIN` and `SET_WEB_LANGUAGE`.
- Success is `{"result":"success"}` unless noted.
- The UI also sends `isTest=false` on all requests, and `notCallback=true` on some writes. Both look like client-side bookkeeping. Whether the firmware needs them is unknown.
- jQuery sends undefined parameters as empty strings. Values such as `+` and `;` must be percent-encoded.
- `getParams({nv:[...]})` (L3230) is a generic multi-read, so any NV name in this document can be combined into one read.
- `SET_NV` (L3399) writes arbitrary name/value pairs. 🛑 Avoid it. The status bar uses it only to set `wifi_5g_enable=1`.

---

## 1. Status polling

### Main poll [UI] (L479 `G`, L495 `H`, parsed in L522 `Z`)

One `multi_data=1` read, repeated 1 s after each reply. The UI also sends `sms_received_flag_flag=0&sts_received_flag_flag=0` when logged in (meaning unknown).

**Base list**: polled even on the login page, so probably readable without a login (inference):

```
mc_modem_main_state,battery_charging,battery_value,battery_vol_percent,network_signalbar,ppp_status,
flux_realtime_tx_thrpt,flux_realtime_rx_thrpt,sim_slot,sim_pin_status,opms_wan_mode,opms_wan_auto_mode,
loginfo,new_version_state,current_upgrade_state,is_mandatory,ppp_dial_conn_fail_counter,
mwan_wanlan1_linkup_speed,mwan_wanlan1_linkdown_speed,mwan_wanlan1_link_mode,mwan_wanlan1_pppoe_status,
mwan_wanlan1_dhcp_status,mwan_wanlan1_link_state,wifi_chip1_ssid1_ssid,wifi_chip2_ssid1_ssid,
sim_spn_name_data,sim_spn_b1_flag,sim_spn_b2_flag,network_simcard_roam,network_provider_fullname,
Z5g_rsrp,network_lte_rsrp,network_rscp,lte_rssi,network_type,bat_ui_charger_type,
bat_power_supply_device,router_bw_switch
```

**Added after login**:

```
dhcp_wan_status,battery_temperature_level,is_charging_expired,EX_SSID1,sta_ip_status,EX_wifi_profile,
wifi_onoff_state,wifi_chip1_ssid1_access_sta_num,wifi_chip2_ssid1_access_sta_num,linkup_speed,
linkdown_speed,lan_ipaddr,wifi_access_sta_num,station_mac,battery_pers,master_device_information,
flux_realtime_tx_bytes,flux_realtime_rx_bytes,flux_realtime_time,flux_limited_disconnect,wifi_dfs_status,
mesh_cap_bind_re_list,flux_monthly_rx_bytes,flux_monthly_tx_bytes,flux_monthly_time,date_month,
flux_data_volume_limit_switch,is_led_night_mode,vpn_client_type,l2tp_status,pptp_status,gre_status,
ipsec_status,vpn_conn_status,flux_data_volume_limit_size,flux_data_volume_alert_percent,
flux_data_volume_limit_unit,cbns_client_enable,app_debug_mode,wifi_lbd_enable,network_rmcc,network_rmnc,
ssid,dial_mode,wan_lte_ca,web_privacy_read_flag,wifi_mesh_sta_access_num,wifi_mesh_lan_access_num,
wifi_mesh_deployed,wifi_start_mode,wifi_mesh_re_num,pppoe_status,static_wan_status,port_status,
sms_received_flag,sms_sts_received_flag,sms_unread_num,wifi_chip1_ssid2_access_sta_num,
wifi_chip2_ssid2_access_sta_num
```

| Field | Meaning and values |
|---|---|
| `loginfo` | `ok` = logged in, anything else = not. The UI tolerates three bad polls before treating the session as lost |
| `mc_modem_main_state` | `modem_init_complete` valid SIM; `modem_sim_undetected`, `modem_undetected` no SIM; `modem_waitpin` PIN required; `modem_waitpuk` PUK required; `modem_imsi_waitnck` network lock (string: "Invalid SIM card"); `modem_sim_destroy`, `modem_destroy` invalid SIM; `modem_ready` |
| `sim_pin_status` | `1` = PIN lock enabled |
| `ppp_status` | `ppp_connected`, `ipv6_connected`, `ipv4_ipv6_connected` = connected; `ppp_connecting`; `ppp_disconnecting`; `ppp_disconnected` |
| `network_signalbar` | Signal icon level; treat missing as `0` |
| `network_type` | See section 3 |
| `network_simcard_roam` | `Internal` or `International` = roaming (when registered and the SIM is ready) |
| `network_provider_fullname` | Operator name |
| `sim_spn_name_data` | SIM provider name as UTF-16 hex. `sim_spn_b1_flag` / `sim_spn_b2_flag` choose between it and the operator name (`getNetWorkProvider` in util.js) |
| `flux_realtime_*_thrpt` | Current rate in **bytes/s** (the UI multiplies by 8 to show bits) |
| `flux_realtime_*_bytes`, `flux_realtime_time` | Current session bytes and seconds |
| `flux_monthly_*_bytes`, `flux_monthly_time` | Monthly bytes and seconds |
| `wifi_onoff_state` | `1` on, `0` off |
| `wifi_access_sta_num` | Connected Wi-Fi client count |
| `station_mac` | Client MACs separated by `;` |
| `sms_received_flag` | `> 0` = new SMS arrived |
| `sms_sts_received_flag` | `> 0` = delivery report arrived |
| `sms_unread_num` | Unread count |
| `opms_wan_mode` | WAN mode; `PPP` is cellular |

### Other home page reads [UI]

| Read | Fields |
|---|---|
| `airplane_mode,is_required_ac_adapter` | `1` = flight mode on, set on the device itself; `1` = UI recommends turning off direct power supply and using a suitable AC adapter |
| Device info (L1733), multi_data | `imei`, `imei_0/1`, `wa_inner_version` (software), `wa_version`, `hardware_version`, `web_red_version`, `model_name`, `market_name`, `LocalDomain`, `lan_ipaddr`, `mac_address`, `wan_ipaddr`, `ipv6_wan_ipaddr`, `pdp_type_ui`, `sim_slot`, SSID fields and more. **AES**: `sim_iccid`, `sim_iccid_0/1`, `sim_msisdn` (phone number), `sim_imsi`, `sim_imsi_0/1` |
| `user_ip_addr` | IP address of the requesting client |

---

## 2. Battery and charging

All reads and writes are plain.

| Field | Meaning and values |
|---|---|
| `battery_vol_percent` | Percentage shown to the user |
| `battery_value` | 0–100, used for icon steps (≤10, ≤25, ≤60, ≤90) and the factory reset check. How it differs from `battery_vol_percent` is unknown |
| `battery_pers` | Bars, `1`–`4` |
| `battery_charging` | `0` not charging, `2` drawn as full, any other value drawn as charging |
| `bat_ui_charger_type` | `3` = fast charging icon; others unknown |
| `bat_power_supply_device` | `1` = direct supply icon; others unknown |
| `battery_temperature_level` | `0` no warning; `1` too cold, charging stopped; `2` too hot, charging stopped; `3` too hot, will shut down |
| `is_charging_expired` | `1` = safe charging mode after long charging; reconnect the charger to release it |

| Feature | Read | Write | Values | Page |
|---|---|---|---|---|
| Battery protection | `battery_protection` (multi_data, L6300) | `BATTERY_PROTECTION_SETTING`: `battery_protection` (L6317) | `1` on, `0` off. Stops charging at about 80% | `#battery_protection` [UI] |
| Power supply | `power_supply_mode` (L6262) | `POWER_SUPPLY_SETTING`: `power_supply_mode` (L6283) | `1` on, `0` off. Runs from the AC adapter and holds the battery at 40–60% | `#power_supply` [UI] |
| Power save | `router_bw_switch` (multi_data, L5869) | `SPEED_LIM_POWER_SAVE_SET`: `router_bw_switch` (L5886) | `1` on, `0` off. ⚠️ Limits data speed | `#power_save` [UI] |

[shared]: `SET_AUTO_POWER_SAVE` (`auto_power_save`), `PERFORMANCE_MODE_SETTING` (`performance_mode`), `MGMT_CONTROL_POWER_ON_SPEED` (fast boot; disabled in config), `SET_THERMAL_CONTROL`.

---

## 3. Signal and network information

### `network_type` values (util.js)

| Group | Values |
|---|---|
| 2G | `GSM`, `GPRS`, `EDGE` |
| 3G | `UMTS`, `HSDPA`, `HSUPA`, `HSPA`, `HSPA+`, `DC`, `DC-HSPA`, `DC-HSPA+` |
| 4G | `LTE`, `LTE_CA`, `LTE_A`, `EHRPD` (shown as 4G+ when `wan_lte_ca` is `ca_activated` or `ca_deactivated`); `LTE-NSA` is shown as 5G |
| 5G NSA | `ENDC` |
| 5G SA | `SA`, `5G`; the raw value `NR5G-SA` is normalised to `SA` |
| None | `limited_service` (also with a space, or empty), `no_service` |

### Signal read [UI] (L2933; home page, every 1 s)

```
lte_multi_ca_scell_sig_info,nr_multi_ca_scell_info,network_type,network_rssi,network_rscp,network_lte_rsrp,
Z5g_snr,Z5g_rsrp,network_ZCELLINFO_band,network_Z5g_dlEarfcn,network_lte_ca_pcell_arfcn,
network_lte_ca_pcell_band,network_lte_ca_scell_band,network_lte_ca_pcell_bandwidth,bandwidth,
network_lte_ca_scell_info,network_lte_ca_scell_bandwidth,wan_lte_ca,network_Z_PCI,network_Z5g_CELL_ID,
Z5g_SINR,network_cell_id,lte_ca_scell_arfcn,lte_multi_ca_scell_info,network_Z5g_PCI,
network_Z5g_CELLINFO_band,nr5g_action_band,network_sinr,network_ecio,network_Z_dl_earfcn,wan_active_band,
nr5g_action_channel,lte_rsrq,Z5g_rsrq,nr5g_nsa_bandwidth,Z5g_rssi,lte_pci,wan_active_channel,lte_rssi
```

Main signal value by type: 2G `network_rssi`, 3G `network_rscp`, 4G `network_lte_rsrp`, 5G `Z5g_rsrp`.
Format as dBm. Positive numbers are shown negated, and `-32768` or empty means no value. `Z5g_SINR` is in dB.

### Detailed cell information [UI] (`#network_info`, L5961, every 3 s)

`cmd=network_information,Lte_ca_status,Nr_ca_status,network_rmcc,network_rmnc,network_lac_code&multi_data=1`

The JS reads these as top-level response fields:

| Tech | Fields |
|---|---|
| LTE | `Lte_bands`, `Lte_bands_widths` (kHz; UI divides by 1000), `Lte_fcn`, `Lte_pci`, `lte_pci`, `Lte_cell_id`, `Lte_snr`, `lte_rsrp`, `lte_rsrq`, `lte_rssi` |
| LTE secondary cells, comma lists | `Lte_s_cell_bands`, `Lte_s_cell_bands_widths`, `lte_pci_scc`, `lte_fcn_scc` |
| NR | `Nr_bands`, `Nr_band_widths` (kHz), `Nr_fcn`, `Nr_pci`, `Nr_cell_id`, `Nr_snr`, `Nr_signal_strength`, `nr_rsrp`, `nr_rsrq`, `nr_rssi` |
| NR secondary cells | `Nr_s_cell_bands`, `Nr_s_cell_bands_widths`, `nr_pci_scc`, `nr_fcn_scc` |
| 3G | `wcdma_fcn`, `wcdma_signal_strength`, `wcdma_pci`, `wcdma_cell_id`, `wcdma_bands`, `wcdma_bands_widths`, `wcdma_snr` |

- `Lte_ca_status` / `Nr_ca_status`: `on` = CA active, empty = no CA, anything else = inactive.
- PLMN is `network_rmcc` plus `network_rmnc` padded to two digits. `network_lac_code` is shown as TAC.
- The UI splits a cell ID into eNodeB (all but the low 8 bits) and cell (low 8 bits). It does the same for NR.

Traffic figures on that page (L6323, multi_data): `peak_rx_bytes`, `peak_tx_bytes` (shown as rates), `flux_realtime_rx_thrpt`, `flux_realtime_tx_thrpt`, `flux_total_rx_packets`, `flux_total_tx_packets` (shown as byte volumes despite the names).

### Diagnosis [UI] (`#diagnosis`, L3536)

One large multi-read. Useful extras: `ppp_dial_fail_times`, `apn_wan_apn`, `apn_mode`, `dhcpEnabled`, `upnpEnabled`, `DMZEnable`, `prefer_dns_auto`, `standby_dns_auto`, `ACL_mode`, `sim_pinnumber`, `puknumber`.

---

## 4. Data connection and network mode

| Action | Request | Used by |
|---|---|---|
| Connect ⚠️ | `CONNECT_NETWORK`, no parameters (L369). Then poll `ppp_status` until connected; the UI allows 10 s | Home, `#diagnosis` [UI] |
| Disconnect ⚠️ | `DISCONNECT_NETWORK`, no parameters (L389). Then poll for `ppp_disconnected` | Home, `#diagnosis` [UI] |
| Read connection mode | `cmd=ConnectionMode`, single (L646). Returns `connectionMode`, `autoConnectWhenRoaming` (`on`/`off`) | `#mobile_network` [UI] |
| Set connection mode ⚠️ | `SET_CONNECTION_MODE` (L639): `ConnectionMode` = `auto_dial` or `manual_dial`; `dial_roam_setting_option` = `on` or `off` (roaming; may cost money) | `#mobile_network` [UI] |
| Read network mode | multi: `network_current_network_mode,m_netselect_save,network_net_select_mode,network_m_netselect_contents,network_net_select,ppp_status,mc_modem_main_state` (L266). The UI uses `network_net_select` | `#mobile_network` [UI] |
| Set network mode ⚠️ | `SET_BEARER_PREFERENCE`: `BearerPreference` (L287) | `#mobile_network` [UI] |

`BearerPreference` values offered on this device:

| Value | Label |
|---|---|
| `WL_AND_5G` | 5G/4G/3G (the default choice; others show a coverage warning) |
| `LTE_AND_5G` | 5G NSA |
| `Only_5G` | 5G SA |
| `WCDMA_AND_LTE` | 4G/3G |
| `Only_LTE` | 4G only |

[shared]
- Operator scan ⚠️: `SCAN_NETWORK` (L323), poll `m_netselect_status` until it is not `manual_selecting`, then read `network_m_netselect_contents` (`state,name,numeric,rat;...`).
- Manual registration ⚠️: `SET_NETWORK` (L547) with `NetworkNumber`, `Rat` (0, 2, 7 or 12); poll `m_netselect_result` for `manual_success` or `manual_fail`.
- SIM slot ⚠️: `SET_SIM_SLOT` (L6107) with `sim_slot`; poll `switch_sim_result` (`0` success, `2` failure).
- `UNLOCK_NETWORK` 🛑 (`unlock_network_code`), `SET_DUAL_SIM_SMART_SWITCH`, `CAR_MODE_SETTING`, `WAN_OPERATE_MODE_SET` (`operate_mode`).

---

## 5. Band and cell lock [UI] (`#network_debug`)

⚠️ **After each successful write on this page the UI immediately sends `REBOOT_DEVICE`.** The strings say the settings take effect after a restart.

| Action | Request |
|---|---|
| Read supported bands | multi: `frequency_support_4g,frequency_support_5g` (JSON arrays). Fallbacks in config: LTE 1,3,5,8,34,39,40,41; NR 1,5,8,28,41,78 |
| Read band locks | `lte_band_lock`, `nr_band_lock`: comma-separated band numbers |
| Set LTE bands 🛑 | `LTE_BAND_LOCK`: `lte_band_lock` = e.g. `1,3,40` (L4342) |
| Set NR bands 🛑 | `NR_BAND_LOCK`: `nr_band_lock` = e.g. `41,78` (L4734) |
| Neighbour cells | `cmd=neighbor_cell_info` (L6125, every 10 s). Array of `band`, `earfcn`, `pci`, `rsrp`, `rsrq`, `sinr` |
| Locked cells | `cmd=locked_cell_info` (L6138). Array of `rat` (`12` = 4G, otherwise 5G), `pci`, `earfcn` |
| Lock a cell 🛑 | `CELL_LOCK` (L4722): `pci` (0–1007), `earfcn` (0–1000000), `rat` = `12` LTE or `16` NR. Up to 15 cells |
| Unlock all cells ⚠️ | `UNLOCK_ALL_CELL`, no parameters (L6163) |

- The UI warns that a wrong cell lock can cause an "unrecoverable abnormal" state.
- With no band ticked the UI sends an empty list. The effect is unknown, so don't allow it.

[shared]: `SET_NETWORK_BAND_LOCK`, `WAN_PERFORM_NR5G_BAND_LOCK`, `NR5G_LOCK_CELL_SET`.

---

## 6. APN [UI] (`#mobile_network`)

**Read** (L404), multi_data: `apn_interface_version`, `APN_config0`–`19`, `ipv6_APN_config0`–`19`, `apn_auto_config`, `apn_ipv6_apn_auto_config`, `apn_mode`, `apn_Current_index`, `apn_num_preset`, and the current profile fields. The full list is in L404–L418.

- If `apn_interface_version >= 2`, use the `*_ui` fields: `profile_name_ui`, `wan_apn_ui`, `pdp_type_ui`, `ppp_auth_mode_ui`, `ppp_username_ui`, `ppp_passwd_ui`, and the `ipv6_*_ui` versions. Otherwise use `apn_m_profile_name`/`profile_name`, `apn_wan_apn`, `apn_pdp_type` and so on.
- **AES**: every `APN_configN`, `ipv6_APN_configN`, `apn_auto_config`, `apn_ipv6_apn_auto_config`, and the password fields. The rest is plain.
- `apn_mode`: `auto` or `manual`.
- Each decrypted `APN_configN` is one profile with fields separated by `($)`:

| Index | Field |
|---|---|
| 0 | Profile name |
| 1 | APN |
| 4 | Authentication |
| 5 / 6 | Username / password |
| 7 | PDP type |
| 10 / 11 / 12 | DNS mode / DNS 1 / DNS 2 |
| 2, 3, 8, 9 | Not read by the UI; unknown |

- The decrypted auto lists hold several profiles separated by `||`.

**Write**: all use `APN_PROC_EX`.

| Action | Parameters |
|---|---|
| Add or edit (L457) | `apn_action=save`, `apn_mode=manual`, `profile_name`, `apn_wan_dial=*99#`, `apn_select=manual`, `apn_pdp_type` = `IP`, `IPv6` or `IPv4v6`, `apn_pdp_select=auto`, `apn_pdp_addr=` (empty), `index`; plus the v4 and/or v6 group below |
| – v4 group (`IP`, `IPv4v6`) | `apn_wan_apn`, `apn_ppp_auth_mode`, `apn_ppp_username`, `apn_ppp_passwd` (**AES**), `dns_mode`, `prefer_dns_manual`, `standby_dns_manual` |
| – v6 group (`IPv6`, `IPv4v6`) | `apn_ipv6_wan_apn`, `apn_ipv6_ppp_auth_mode`, `apn_ipv6_ppp_username`, `apn_ipv6_ppp_passwd` (**AES**), `ipv6_dns_mode`, `ipv6_prefer_dns_manual`, `ipv6_standby_dns_manual` |
| Use automatic APN ⚠️ (L438) | `apn_mode=auto` only |
| Set default ⚠️ (L438) | `apn_mode=manual`, `apn_action=set_default`, `set_default_flag=1`, `apn_pdp_type`, `index` |
| Delete 🛑 (L424) | `apn_action=delete`, `apn_mode=manual`, `index` |

- Authentication: `none`, `chap`, `pap`. This UI always sends `dns_mode=auto` with empty DNS values.
- `index` is the position in the manual profile list; a new profile uses the current list length. Maximum 10 profiles.
- The UI refuses to delete index 0 or the active profile.
- Limits: APN 1–64 of `0-9a-zA-Z.-`, not starting or ending with `.` or `-`. No field may contain `($)`.

---

## 7. Data usage and limits [UI] (`#traffic_alert`)

**Read** (L1954), multi_data: `flux_data_volume_limit_switch,flux_data_volume_limit_unit,flux_data_volume_limit_size,flux_data_volume_alert_percent,flux_monthly_tx_bytes,flux_monthly_rx_bytes,flux_monthly_time,flux_auto_clear_flow_data_switch,flux_clear_date,flux_limited_disconnect`

**Write limits**: `DATA_LIMIT_SETTING` (L1972)

| Parameter | Values |
|---|---|
| `flux_data_volume_limit_switch` | `1` on, `0` off |
| `flux_data_volume_limit_unit` | `data` or `time`; sent only when on |
| `flux_data_volume_limit_size` | For data, `<number>_<multiplier>`: `1` = MB, `1024` = GB, `1048576` = TB (`50_1024` = 50 GB). For time, hours. Sent only when on |
| `flux_data_volume_alert_percent` | 1–100; sent only when on |
| `flux_auto_clear_flow_data_switch` | `on` or `off` |
| `flux_clear_date` | Day of month, 1–31 |
| `flux_limited_disconnect` | `1` = cut data at the limit ⚠️, `0` = don't |
| `notify_deviceui_enable` | Always `0` |

**Correct the usage counter** 🛑: `FLOW_CALIBRATION_MANUAL` (L3223): `calibration_way` = `data` or `time`; `data` in bytes; `time` in seconds; the unused one is `0`. The UI sends this after every save of the limits form.

[shared]: `RESET_DATA_COUNTER` 🛑 (L2951, no parameters); per-user counters `USER_FLOW_STATISTIC_SET`, `USER_FLOW_STATISTIC_CLEAR`, `userflowCount`.

---

## 8. Wi-Fi

### Reads

| Read | Response |
|---|---|
| `cmd=queryWiFiModuleSwitch` (L3672) | `WiFiModuleSwitch`: `1` on, `0` off, another value = still changing; the UI polls each second after a change |
| `cmd=queryAccessPointInfo` (L3705) | `ResponseList[]`, one entry per access point |
| `cmd=queryWpsStatus` (L3745) | `ResponseList[]`: `ChipIndex`, `ActiveWpsAccessPointIndex`, `WpsStatus` (`1` = running; blocks Wi-Fi changes), `WpsMode` |
| `cmd=queryWiFiCoverage` (L3880) | `WiFiCoverage` |
| multi: `wifi6_mode,wifi_lbd_enable,airplane_mode,wifi_syncparas_flag` | `wifi6_mode` `1` on; `wifi_lbd_enable` `1` = band steering on |

`ResponseList` entry: `ChipIndex` (`0` = 2.4 GHz, `1` = 5 GHz), `AccessPointIndex` (`0` main, `1` guest), `AccessPointSwitchStatus`, `SSID`, `AuthMode`, `EncrypType`, `Password` (**AES(B64)**), `ApMaxStationNumber`, `ApIsolate`, `ApBroadcastDisabled` (`1` = hidden), `QrImageUrl`, `QrImageShow`, `CountryCode`, `Band`, `WirelessMode`, `Channel`, `BandWidth`, `Pmf_switch`, `GuestSSIDActiveTime`.

**QR code**: `QrImageUrl` is an image on the router. A TUI can draw its own from the SSID, `AuthMode` and password.

### Writes [UI] (`#wifi_main_ssid`)

| Action | Request |
|---|---|
| Wi-Fi off ⚠️ | `switchWiFiModule` with `SwitchOption=0` (L3691). Wi-Fi clients, including the TUI, lose access; it must be turned back on over USB or on the device |
| Choose band / turn on ⚠️ | `switchWiFiChip` (L3700): `ChipEnum` = `chip1` (2.4 GHz) or `chip2` (5 GHz); `GuestEnable=0` always |
| Wi-Fi 6 ⚠️ | `WIFI6_MODE_SETTING`: `wifi6_mode` = `1` or `0` (L6294) |
| Change SSID, password, security ⚠️ | `setAccessPointInfo` (L3721), below |

This UI offers 2.4 GHz **or** 5 GHz **or** off. `chip1chip2` appears in the code as a fallback value; whether this device can run both is unknown.

`setAccessPointInfo` parameters as the UI sends them:

| Parameter | Value |
|---|---|
| `ChipIndex`, `AccessPointIndex` | `0`, `0`. The form always uses these, even when 5 GHz is selected |
| `SSID` | Plain, at most 32 |
| `AuthMode` | `OPEN`, `WPA2PSK`, `WPA3PSK`, `WPA2PSKWPA3PSK` |
| `EncrypType` | `CCMP`, or `NONE` for `OPEN` |
| `Password` | **AES(B64)**, 8–63 characters; omitted for `OPEN` |
| `ApMaxStationNumber` | 1–16 |
| `ApBroadcastDisabled` | `0` visible, `1` hidden |
| `ApIsolate` | `0` (no control in the template, so always 0) |
| `QrImageShow`, `lan_sec_ssid_control`, `wifi_syncparas_flag` | Sent empty |

If the access point is being switched on or off, the service sends only the new `AccessPointSwitchStatus` and leaves out the SSID settings. All Wi-Fi clients must reconnect after a change.

### Sleep [UI] (`#sleep_mode`)

- Read `cmd=sleep_sysIdleTimeToSleep` (L1294).
- Write ⚠️ `SET_WIFI_SLEEP_INFO`: `sleep_sysIdleTimeToSleep` (L1315) = `-1` never, or minutes: `5`, `10`, `20`, `30`, `60`, `120`.
- The UI first checks that Wi-Fi is on and WPS is not running.

### Not available in this UI

- **Guest Wi-Fi**: no control. [shared] `setAccessPointInfo` with `AccessPointIndex=1` and `GuestSSIDActiveTime`; `queryWiFiGuestLeftTime` returns seconds.
- **Separate 5 GHz form, sync and PMF**: [UI-hidden] `setAccessPointInfo_24G_5G_ALL` (L4298). It sends passwords as **B64 only**, not AES.
- [shared] WPS `startWps`; coverage `setWiFiCoverage`; channel and bandwidth `queryWiFiChipAdvancedInfo`, `setWiFiChipAdvancedInfo`; timed on/off `SAVE_TSW`; older `SET_WIFI_SSID1_SETTINGS`, `SET_WIFI_INFO`, `SET_WIFI_SECURITY_INFO`.

---

## 9. Connected clients, block and allow lists

### Clients [UI] (`#station_info`, every 3 s)

| Read | Response |
|---|---|
| `cmd=station_list` (L195) | `station_list[]`: `mac_addr`, `hostname`, `ip_addr`, `ULSpeed`, `DLSpeed` (bytes/s), `mac_bind_flag` |
| `cmd=hostNameList` (L3082) | `devices[]`: `mac`, `hostname`; user names that override `hostname` |

`mac_bind_flag`: `1` static (can be unbound), `2` DHCP (can be bound), `3` user-set.

[UI-hidden]: `cmd=lan_station_list` (L216) for wired clients. [shared]: `queryStationList`, grouped by access point.

| Action [UI] | Request |
|---|---|
| Rename | `EDIT_HOSTNAME`: `mac`, `hostname` (L3097) |
| Bind IP | `DHCP_RESERVATION_TO_STATIC`: `host_name_web`, `mac_addr_web`, `ip_addr_web` (L3271) |
| Unbind IP | `DHCP_RESERVATION_DEL`: `mac_addr` = `<mac>;` (in `station_info.js`) |
| Read bound addresses | `cmd=current_static_addr_list` → array of `hostname`, `mac`, `ip`, `domain` (L3304) |

### Block and allow lists [UI] (`#station_info`, `#wireless_filter`)

- Read: `cmd=queryDeviceAccessControlList` (L3555) → `AclMode`, `BlackMacList`, `BlackNameList`, `WhiteMacList`, `WhiteNameList`.
- Write ⚠️: `setDeviceAccessControlList` (L3910) with the same five parameters.
- `AclMode`: `2` = block list active, `1` = allow list active. `0` is probably off, but no label confirms it.
- Lists are separated **and terminated** by `;`, with names in the same order as MACs. Up to 32 entries.
- Each write replaces everything, so read first, change one list, and send all five back.
- The UI shows the block button only when `AclMode` is already `2`. It sends `AclMode=2` to block or unblock (adding a MAC by hand on `#wireless_filter` keeps the current mode), and refuses to block the client whose IP equals `user_ip_addr`.
- 🛑 `AclMode=1` without your own MAC in the allow list locks you out. This UI has no control for switching modes.

### Access time rules per client [UI-hidden]

The page code and dialogs exist, but nothing in the template opens the per-client page. The one exception is that blocking a client that has rules also sends `CHILD_MAC_RULE_CLEAR`.

- Read: `cmd=child_mac_rule_info&mac_addr=<mac>` (L3024) → `child_mac_rule_info`.
- Rule format: `<mac>;<days>+<HH:MM>,<HH:MM>,<enabled>;...` with days as digits, `0` = Sunday (`135+08:00,20:00,1`). At most 10 rules per client and 10 managed clients.
- Whether a rule allows or denies access in that window is not stated clearly; the label is `restricted_time_list`.
- Write ⚠️: `CHILD_MAC_RULE_ADD` (`child_mac_rule_info`), `CHILD_MAC_RULE_UPDATE` (`mac_addr`, `child_mac_rule_info`), `CHILD_MAC_RULE_CLEAR` 🛑 (`mac_addr`).
- Speed priority, `SET_WIFI_SPEED` (L5281), is hidden too: `wifi_speed_control_enable`, `wifi_speed_high_mac_list`, `wifi_speed_low_mac_list`.

---

## 10. Upstream Wi-Fi (station mode) — not available in this UI

`AP_STATION_SUPPORT` is `false` in `config.js` and the device config doesn't override it. The menu has no page for it, and no page module calls the functions below except where noted. Firmware support is unknown.

| Purpose [shared] | Request |
|---|---|
| Enable | `WIFI_STA_CONTROL`: `wifi_sta_connection`, `ap_station_mode` (L2149). Read: `wifi_sta_connection,ap_station_mode,mesh_switch` |
| Scan ⚠️ | `WLAN_SET_STA_REFRESH` (L2196), then read `scan_finish,EX_APLIST,EX_APLIST1,EX_APLIST2,EX_APLIST3` (`scan_finish=0` = still running) |
| Scan entry | `fromProvider,connectStatus,ssid,signal,channel,authMode,encryptType`, separated by `;`. Lists 0–1 are 2.4 GHz, 2–3 are 5 GHz |
| Connect ⚠️ | `WLAN_SET_STA_CON` (L2335): `EX_SSID1`, `EX_AuthMode`, `EX_EncrypType`, `EX_DefaultKeyID`, `EX_WEPKEY`, `EX_WPAPSK1`, `EX_wifi_profile`, `wifi_connect_chip_select`. The caller's password encoding isn't on the device: unknown |
| Disconnect ⚠️ | `WLAN_SET_STA_DISCON` (L2345) |
| Saved networks | Read `wifi_profile`, `wifi_profile1`–`5`, `wifi_profile_num`; write `WIFI_SPOT_PROFILE_UPDATE` (L2291) |

The main poll still reads `EX_SSID1`, `EX_wifi_profile` and `sta_ip_status` (`connect`, `connecting`). If `EX_SSID1` is set and connected, the status bar also reads the saved networks.

---

## 11. SMS [UI] (`#sms`)

### Command status

`cmd=sms_cmd_status_info&sms_cmd=<n>` → `sms_cmd_status_result`: `3` success, `2` failure, otherwise poll again after 1 s.

| `sms_cmd` | Operation |
|---|---|
| 1 | SMS storage ready (check before the first list) |
| 3 | Save settings |
| 4 | Send |
| 5 | Save draft |
| 6 | Delete |

### Read

| Read | Details |
|---|---|
| `cmd=sms_data_total` (L887) | `page` (from 0), `data_per_page` (UI uses 500), `mem_store=1` (device storage), `tags` (`10` = all, `1` = unread), `order_by=order by id desc` → `messages[]` |
| `cmd=sms_capacity_info` (L351) | `sms_nv_total`, `sms_nv_rev_total`, `sms_nv_send_total`, `sms_nv_draftbox_total`, and `sms_sim_*` versions |
| `cmd=sms_status_rpt_data` (L1057) | `page`, `data_per_page` → `messages[]`; `content` is plain: `1` delivered, `2` not delivered, `3` sending |

Message fields:

| Field | Meaning |
|---|---|
| `id` | Message ID |
| `number`, `content` | **AES(B64)**: decrypt, then Base64-decode to UTF-8 |
| `tag` | `0` read, `1` unread, `2` sent, `3` send failed, `4` draft |
| `date` | `yy,MM,dd,HH,mm,ss,...` |
| `draft_group_id` | Draft group |
| `received_all_concat_sms` | `0` = parts of a long message are missing |

### Write

| Action | Request |
|---|---|
| Send (costs money) | `SEND_SMS` (L920), below; wait 1 s, then poll `sms_cmd=4` |
| Mark read | `SET_MSG_READ`: `msg_id` = `<id>;<id>;`, `tag=0` (L1046) |
| Delete 🛑 | `DELETE_SMS`: `msg_id` = `<id>;<id>;` (L986); poll `sms_cmd=6` |
| Delete all 🛑 | `ALL_DELETE_SMS`: `which_cgi=native_inbox` (L960). The UI then polls the *field* `sms_cmd_status_info` (`3` done, `2` failed) |

`SEND_SMS` parameters:

| Parameter | Value |
|---|---|
| `Number` | **AES** of the plain number. One recipient per request |
| `MessageBody` | **AES** of the text as uppercase hex: 4 digits per UTF-16 unit, except a surrogate pair, which becomes one 5–6 digit code point |
| `encode_type` | `GSM7_default` if every character is in the GSM-7 table, otherwise `UNICODE`. The body is hex either way |
| `sms_time` | `yy;MM;dd;HH;mm;ss;<offset hours>`, e.g. `26;12;23;12;30;00;+3` |
| `ID` | `-1` |

Input limit: 765 GSM-7 characters or 335 Unicode characters (5 parts). GSM-7 extension characters count twice.

### Settings (`#sms_setting`, in the menu file but not linked from the sidebar)

- Read `cmd=sms_parameter_info` (L1195): `sms_para_sca` (centre number), `sms_para_status_report`, `sms_para_mem_store`, `sms_para_validity_period` (143 = 12 hours, 167 = 1 day, 173 = 1 week, 244 or 255 = maximum).
- Write `SET_MESSAGE_CENTER` (L1226): `MessageCenter`, `save_time` = `twelve_hours`, `one_day`, `one_week` or `largest`, `status_save` = `1` or `0`, `save_location=native`; poll `sms_cmd=3`. Only the centre number has a visible control. ⚠️ A wrong centre number stops sending.

[shared]: `SAVE_SMS` (drafts). The phone book (`pbm_*`) is disabled by `HAS_PHONEBOOK=false`.

---

## 12. PIN and PUK [UI] (`#pin_management`, login page)

Read (L1101), multi_data: `sim_pinnumber,sim_pin_status,puknumber` = PIN attempts left, PIN lock on (`1`), PUK attempts left. The template labels `sim_pinnumber` "Attempts Left"; the same meaning for `puknumber` is inferred from the login page.

| Action | Request (all numbers **AES**) |
|---|---|
| Turn PIN lock on | `ENABLE_PIN`: `OldPinNumber` (L1117) |
| Change PIN | `ENABLE_PIN`: `OldPinNumber`, `NewPinNumber` (L1147) |
| Turn PIN lock off | `DISABLE_PIN`: `OldPinNumber` (L1132) |
| Unlock with PIN | `ENTER_PIN`: `PinNumber` (L855) |
| Unlock with PUK | `ENTER_PUK`: `PUKNumber`, `PinNumber` = new PIN (L872) |

🛑 Wrong attempts lock the SIM: PIN failures lead to PUK, and PUK failures can disable the SIM for good. Always show the attempts left. PIN is 4–8 digits, PUK 8 digits.

---

## 13. Router, LAN and DHCP [UI] (`#router_setting`)

Read (L1157), multi_data: `lan_ipaddr,lan_netmask,mac_address,dhcpEnabled,dhcpStart,dhcpEnd,dhcpLease_hour,mtu,tcp_mss`

| Action | Request |
|---|---|
| LAN / DHCP ⚠️ | `DHCP_SETTING` (L1178): `lanIp`, `lanNetmask`, `lanDhcpType` = `SERVER` or `DISABLE`; with `SERVER` also `dhcpStart`, `dhcpEnd`, `dhcpLease` (hours, 1–65535); `dhcp_reboot_flag=1`; `mac_ip_reset` = `1` if the subnet changed, otherwise `0`. **The strings say the device restarts.** Changing `lanIp` moves the API address |
| MTU / MSS | `SET_DEVICE_MTU` (L1189): `mtu` 1300–1500, `tcp_mss` 1260–1460, at least 40 below the MTU |
| NAT [UI-hidden] | `NAT_SETTING`: `nat_mode` = `0` off, empty = on (L5222). Read `nat_mode,telnet_lan_enable,telnet_wan_enable` |
| USB mode ⚠️ (`#usb_internet_protocol`) | Read `usb_network_protocal`; write `SET_USB_NETWORK_PROTOCAL`: `usb_network_protocal` = `0` auto, `1` RNDIS, `2` CDC-ECM (L6070). The UI reboots afterwards. The misspelling is real |
| File sharing ⚠️ (`#file_sharing`) | Read `samba_switch,samba_username,samba_password` (password **AES**); write `SAMBA_SETTING`: `samba_switch`, `samba_password` (**AES**, only when on) (L6191). The UI reboots if anything changed |

[shared]: port forwarding `FW_FORWARD_ADD`, UPnP `UPNP_SETTING`, DMZ `DMZ_SETTING`, port filter, port map, DDNS, VPN.

---

## 14. Reboot, shutdown and reset [UI] (`#system_setting`)

| Action | Request |
|---|---|
| Reboot ⚠️ | `REBOOT_DEVICE`, no parameters (L2778) |
| Shut down ⚠️ | `SHUTDOWN_DEVICE`, no parameters (L2789). The UI then logs out. Turning it back on needs physical access |
| Factory reset 🛑 | `RESTORE_FACTORY_SETTINGS_EXTEND`: `delete_user_data` = `0` or `1` (L1245). `1` also erases photos, videos, files, contacts, SMS and the file sharing password. The UI refuses when `battery_value < 10` |
| Read schedule | multi: `reboot_timeframe_hours1,reboot_timeframe_hours2,reboot_dow,reboot_dod,reboot_schedule_enable,reboot_schedule_mode,reboot_hour1,reboot_min1,reboot_hour2,reboot_min2` (L3650) |
| Set schedule ⚠️ | `FIX_TIME_REBOOT_SCHEDULE` (in `system_setting.js`) with all of those fields |

Schedule values: `reboot_schedule_mode` `1` = weekly (`reboot_dow` 0–6, 0 = Sunday, with `reboot_hour1`/`min1`) or `2` = every N days (`reboot_dod` 1–30, with `reboot_hour2`/`min2`). Hours are the start of a 2-hour window (`0`, `2` … `22`). The UI checks `systime_mode,sntp_syn_done,nitz_sync_flag` first for a synchronised clock.

---

## 15. LED and NFC

| Feature | Read | Write | Notes |
|---|---|---|---|
| Indicator light [UI] (`#indicator_light`) | `indicator_light_switch` (L6077) | `INDICATOR_LIGHT_SETTING`: `indicator_light_switch` = `1` or `0` (L6098) | Shown only if `is_support_indicator_light` is `1` |
| NFC [UI] (`#nfc_setting`) | `web_wifi_nfc_switch` (multi_data, L5185) | `WIFI_NFC_SET`: `web_wifi_nfc_switch` = `1` or `0` (L5173) | On writes the Wi-Fi details to the NFC tag, off clears them. Wi-Fi must be on |

[shared]: LED night mode `SET_DEVICE_LED`, `ODU_LED_SWITCH_SET`.

---

## 16. Firmware update (FOTA) [UI] (`#ota_update`, status bar)

| Read | Values |
|---|---|
| `new_version_state` | New version: `1`, `version_has_new_critical_software` (mandatory), `version_has_new_optional_software`. None: `0`, `version_no_new_software`. Busy: `version_checking`, `version_processing`, `version_start`, `in_session`. Failed: `version_checking_failed`, `network_unavailable`. Also `version_roaming`, `version_number_abnormal`, `version_idle` |
| `current_upgrade_state` | `fota_idle`, `checking`, `accept`, `connecting_server`, `connect_server_success`, `connect_server_failed`, `server_unavailable`, `network_unavailable`, `downloading`, `download_success`, `download_failed`, `upgrade_pack_redownload`, `upgrade_pack_check_ok`, `upgrade_pack_error`, `verify_failed`, `pkg_exceed`, `low_battery`, `upgrade_prepare_install` |
| `dm_new_version,dm_description` | Version and release text |
| `pack_size_info` | `pack_total_size`, `download_size`; progress is the ratio |
| `if_has_select` | `none`, `accept`, `cancel`, `downloading_cancel` |
| `dm_update_package_file_exist` | `1` = package already downloaded |
| `upgrade_result` | `success`, `fail` |
| `dm_update_successful_time`, `newsoftware_remind_times` | Last update time; postponements left |
| `cmd=GetUpgAutoSetting` (L2901) | `UpgMode`, `UpgIntervalDay`, `UpgRoamPermission` |

| Write | Parameters |
|---|---|
| `IF_UPGRADE` (L2895) | `select_op` = `check` (also send `ota_manual_check_roam_state=1`), `1` install ⚠️ (downloads and restarts), `0` postpone, `2` cancel the download |
| `SetUpgAutoSetting` (L2919) | `UpgMode` `1`/`0`, `UpgIntervalDay` in days (strings mention every day, 15 and 30; the privacy page sends 7; no control for it on the update page), `UpgRoamPermission` `1`/`0`. ⚠️ Automatic updates install around midnight |
| `RESULT_RESTORE` (L2942) | Clears a failed result |

The UI refuses to check when `battery_vol_percent <= 30`.

---

## 17. Login password, logout and first run

| Action | Request |
|---|---|
| Change login password [UI] (`#password_management`) ⚠️ | `CHANGE_PASSWORD` (L1091): `oldPassword` = `SHA256(old)` from util.js, `newPassword` = **AES** of the plain password. 1–32 characters. Failure means the old password was wrong |
| Log out [UI] | `LOGOUT`, no parameters (L1076) |
| Login lock state [UI] (L744) | multi: `mc_modem_main_state,puknumber,sim_pinnumber,opms_wan_mode,psw_fail_num_str,login_lock_time,SleepStatusForSingleChipCpe`. `psw_fail_num_str` = attempts left (of 5); `login_lock_time` = seconds, 300 by default |
| First-run check [UI] | `web_wifi_password_init_flag`, `web_privacy_read_flag`; `0` sends the browser to the setup or privacy page |
| First-run Wi-Fi setup ⚠️ | `WEB_WIFI_PASSWORD_INIT_SET` (L5572): `SSID`, `wifi_password` **AES(B64)**, `AuthMode`, `wifi_lbd_enable`, and `*_5G` versions |
| Privacy notice | `SET_PRIVACY_NOTICE`: `web_privacy_read_flag`, `zte_after_sales_improv_switch` |
| UI language | Read `Language,cr_version,wa_inner_version`; write `SET_WEB_LANGUAGE`: `Language` (no `AD`) |

---

## 18. Menu coverage

Pages in `menu.js`: login, change_password, privacy_policy, home, sms, router_setting, traffic_alert, mobile_network, wireless_filter, station_info, wifi_main_ssid, password_management, pin_management, ota_update, network_info, diagnosis, system_setting, nfc_setting, indicator_light, usb_internet_protocol, network_debug, sleep_mode, file_sharing, sms_setting, power_save, power_supply, battery_protection, elabelling (no API calls).

- **No page for USSD.** `USSD_PROCESS` is only in the shared service (`getUSSDResponse` L1980). See [ussd-api.md](ussd-api.md).
- Mesh reads (`wifi_mesh_topo_graph_list`, `mesh_switch` and others) are called by some pages, but there is no mesh page.
- `service.js` has many more commands for other ZTE models: VoIP, VPN, TR-069, mesh, multi-WAN, DLNA, SD card, STK, logs. Treat them all as [shared].

## 19. Open questions to test live

1. Which base poll fields can be read without a login.
2. Whether `isTest` and the empty `setAccessPointInfo` parameters are needed.
3. `ChipIndex` for the SSID form when 5 GHz is active, and whether both bands can run together.
4. `battery_charging`, `bat_ui_charger_type` and `bat_power_supply_device` values other than those listed.
5. `AclMode=0`, and what an empty band list does.
6. Whether station mode (section 10) exists in the firmware.

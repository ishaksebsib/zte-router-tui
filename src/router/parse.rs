//! Turns the router's loosely typed JSON into [`RouterState`].

use serde_json::{Map, Value};

use crate::contract::{Charge, Device, MobileData, NetworkMode, RouterState};

pub type Fields = Map<String, Value>;

/// Reads a field as text. The router mixes strings, numbers and booleans freely.
pub fn text(fields: &Fields, key: &str) -> String {
    match fields.get(key) {
        Some(Value::String(s)) => s.trim().to_owned(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => u8::from(*b).to_string(),
        _ => String::new(),
    }
}

pub fn number(fields: &Fields, key: &str) -> Option<i64> {
    let value = text(fields, key);
    value
        .parse()
        .ok()
        .or_else(|| value.parse::<f64>().ok().map(|f| f as i64))
}

fn count(fields: &Fields, key: &str) -> u64 {
    number(fields, key).unwrap_or(0).max(0) as u64
}

pub fn objects<'a>(fields: &'a Fields, key: &str) -> Vec<&'a Fields> {
    fields
        .get(key)
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_object).collect())
        .unwrap_or_default()
}

/// Read every second.
pub const LIVE_FIELDS: &[&str] = &[
    "loginfo",
    "mc_modem_main_state",
    "network_type",
    "wan_lte_ca",
    "network_provider_fullname",
    "network_signalbar",
    "network_rssi",
    "network_rscp",
    "network_lte_rsrp",
    "Z5g_rsrp",
    "ppp_status",
    "battery_vol_percent",
    "battery_charging",
    "battery_temperature_level",
    "flux_realtime_rx_thrpt",
    "flux_realtime_tx_thrpt",
    "flux_realtime_rx_bytes",
    "flux_realtime_tx_bytes",
    "flux_realtime_time",
    "flux_monthly_rx_bytes",
    "flux_monthly_tx_bytes",
];

/// Read every few seconds.
pub const SETTING_FIELDS: &[&str] = &[
    "net_select",
    "battery_protection",
    "flux_data_volume_limit_switch",
    "flux_data_volume_limit_unit",
    "flux_data_volume_limit_size",
    "flux_data_volume_alert_percent",
    "market_name",
];

pub fn apply_live(state: &mut RouterState, f: &Fields) {
    let raw_type = text(f, "network_type");
    let (label, signal_key) = network_label(&raw_type, &text(f, "wan_lte_ca"));
    state.has_service = !label.is_empty();
    state.network = label.to_owned();
    state.network_detail = if state.has_service {
        raw_type
    } else {
        String::new()
    };
    state.operator = text(f, "network_provider_fullname");
    state.sim_problem = sim_problem(&text(f, "mc_modem_main_state"));
    state.bars = count(f, "network_signalbar").min(5) as u8;
    state.signal_dbm = signal_key.and_then(|key| dbm(f, key));
    state.mobile_data = match text(f, "ppp_status").as_str() {
        "ppp_connected" | "ipv6_connected" | "ipv4_ipv6_connected" => MobileData::On,
        "ppp_connecting" => MobileData::Connecting,
        _ => MobileData::Off,
    };
    state.battery = number(f, "battery_vol_percent").map(|v| v.clamp(0, 100) as u8);
    state.charge = match text(f, "battery_charging").as_str() {
        "" => Charge::Unknown,
        "0" => Charge::OnBattery,
        "2" => Charge::Full,
        _ => Charge::Charging,
    };
    state.battery_warning = match text(f, "battery_temperature_level").as_str() {
        "1" => Some("Too cold, so charging has stopped."),
        "2" => Some("Too hot, so charging has stopped."),
        "3" => Some("Too hot. The router will shut down soon."),
        _ => None,
    };
    state.down_rate = count(f, "flux_realtime_rx_thrpt") as f64;
    state.up_rate = count(f, "flux_realtime_tx_thrpt") as f64;
    state.session_secs = count(f, "flux_realtime_time");
    // Firmware B07 always answers 0 here, even after hours of use.
    let session = count(f, "flux_realtime_rx_bytes") + count(f, "flux_realtime_tx_bytes");
    state.session_bytes = (session > 0).then_some(session);
    state.month_down = count(f, "flux_monthly_rx_bytes");
    state.month_up = count(f, "flux_monthly_tx_bytes");
}

pub fn apply_settings(state: &mut RouterState, f: &Fields) {
    state.model = text(f, "market_name");
    state.mode = mode_from_router(&text(f, "net_select"));
    state.battery_protection = match text(f, "battery_protection").as_str() {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    };
    let limited = text(f, "flux_data_volume_limit_switch") == "1"
        && text(f, "flux_data_volume_limit_unit") == "data";
    state.limit_gb = limited
        .then(|| limit_gb(&text(f, "flux_data_volume_limit_size")))
        .flatten();
    state.warn_percent = count(f, "flux_data_volume_alert_percent").min(100) as u8;
}

/// `50_1024` is 50 times 1024 MB.
fn limit_gb(raw: &str) -> Option<f64> {
    let (amount, megabytes) = raw.split_once('_')?;
    let gb = amount.parse::<f64>().ok()? * megabytes.parse::<f64>().ok()? / 1024.0;
    (gb > 0.0).then_some(gb)
}

const MODES: [(NetworkMode, &str); 5] = [
    (NetworkMode::Auto, "WL_AND_5G"),
    (NetworkMode::Nsa5g, "LTE_AND_5G"),
    (NetworkMode::Sa5g, "Only_5G"),
    (NetworkMode::Lte3g, "WCDMA_AND_LTE"),
    (NetworkMode::LteOnly, "Only_LTE"),
];

pub fn mode_to_router(mode: NetworkMode) -> &'static str {
    MODES
        .iter()
        .find(|(m, _)| *m == mode)
        .map_or("WL_AND_5G", |(_, raw)| raw)
}

fn mode_from_router(raw: &str) -> Option<NetworkMode> {
    MODES.iter().find(|(_, r)| *r == raw).map(|(m, _)| *m)
}

fn sim_problem(state: &str) -> Option<&'static str> {
    match state {
        "modem_sim_undetected" | "modem_undetected" => Some("No SIM card."),
        "modem_waitpin" => Some("The SIM needs its PIN. Enter it on the router's web page."),
        "modem_waitpuk" => Some("The SIM is locked and needs its PUK code."),
        "modem_imsi_waitnck" => Some("This router is locked to another network."),
        "modem_sim_destroy" | "modem_destroy" => Some("The SIM card is not valid."),
        _ => None,
    }
}

/// Short label, and the field holding the main signal value for that technology.
fn network_label(raw: &str, carrier_aggregation: &str) -> (&'static str, Option<&'static str>) {
    match raw {
        "GSM" | "GPRS" | "EDGE" => ("2G", Some("network_rssi")),
        "UMTS" | "WCDMA" | "HSDPA" | "HSUPA" | "HSPA" | "HSPA+" | "DC" | "DC-HSPA" | "DC-HSPA+" => {
            ("3G", Some("network_rscp"))
        }
        "LTE" | "LTE_CA" | "LTE_A" | "EHRPD" => {
            let label = if carrier_aggregation.starts_with("ca_") {
                "4G+"
            } else {
                "4G"
            };
            (label, Some("network_lte_rsrp"))
        }
        "LTE-NSA" | "ENDC" | "SA" | "5G" | "NR5G-SA" => ("5G", Some("Z5g_rsrp")),
        // Empty, "no service", "limited_service" and anything unknown.
        _ => ("", None),
    }
}

fn dbm(fields: &Fields, key: &str) -> Option<i32> {
    match number(fields, key)? {
        0 | -32768 => None,
        v => Some(-(v.unsigned_abs() as i32)),
    }
}

/// `queryDeviceAccessControlList`: the block list, or the allow list when that mode is active.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AccessList {
    pub mode: String,
    pub blocked: Vec<(String, String)>,
    /// Kept as received, because every write must send it back.
    pub allowed_macs: String,
    pub allowed_names: String,
}

impl AccessList {
    pub fn parse(f: &Fields) -> Self {
        let names: Vec<String> = split_list(&text(f, "BlackNameList"));
        let blocked = split_list(&text(f, "BlackMacList"))
            .into_iter()
            .enumerate()
            .filter(|(_, mac)| !mac.is_empty())
            .map(|(i, mac)| (mac, names.get(i).cloned().unwrap_or_default()))
            .collect();
        Self {
            mode: text(f, "AclMode"),
            blocked,
            allowed_macs: text(f, "WhiteMacList"),
            allowed_names: text(f, "WhiteNameList"),
        }
    }

    /// The router wants `;` between entries and after the last one.
    pub fn macs(&self) -> String {
        self.blocked
            .iter()
            .map(|(mac, _)| format!("{mac};"))
            .collect()
    }

    pub fn names(&self) -> String {
        self.blocked
            .iter()
            .map(|(_, name)| format!("{};", name.replace(';', " ")))
            .collect()
    }

    pub fn contains(&self, mac: &str) -> bool {
        self.blocked
            .iter()
            .any(|(m, _)| m.eq_ignore_ascii_case(mac))
    }

    pub fn is_blocking(&self) -> bool {
        self.mode == "2"
    }
}

/// Keeps empty names in place, so they still line up with their MAC.
fn split_list(raw: &str) -> Vec<String> {
    let body = raw.strip_suffix(';').unwrap_or(raw);
    if body.is_empty() {
        return Vec::new();
    }
    body.split(';').map(|s| s.trim().to_owned()).collect()
}

/// Merges connected clients, names set by the owner, and blocked clients that are not connected.
pub fn parse_devices(
    stations: &Fields,
    names: &Fields,
    access: &AccessList,
    my_ips: &[String],
) -> Vec<Device> {
    let custom = objects(names, "devices");
    let custom_name = |mac: &str| {
        custom
            .iter()
            .find(|n| text(n, "mac").eq_ignore_ascii_case(mac))
            .map(|n| text(n, "hostname"))
            .filter(|n| !n.is_empty())
    };
    let blocking = access.is_blocking();
    let mut devices: Vec<Device> = objects(stations, "station_list")
        .iter()
        .map(|s| {
            let mac = text(s, "mac_addr");
            let ip = text(s, "ip_addr");
            Device {
                name: custom_name(&mac).unwrap_or_else(|| text(s, "hostname")),
                down_rate: number(s, "DLSpeed").map(|v| v.max(0) as f64),
                up_rate: number(s, "ULSpeed").map(|v| v.max(0) as f64),
                is_me: !ip.is_empty() && my_ips.contains(&ip),
                blocked: blocking && access.contains(&mac),
                ip,
                mac,
            }
        })
        .collect();
    if blocking {
        for (mac, name) in &access.blocked {
            if !devices.iter().any(|d| d.mac.eq_ignore_ascii_case(mac)) {
                devices.push(Device {
                    name: custom_name(mac).unwrap_or_else(|| name.clone()),
                    mac: mac.clone(),
                    blocked: true,
                    ..Device::default()
                });
            }
        }
    }
    for device in &mut devices {
        if device.name.is_empty() {
            device.name = "Unknown".into();
        }
    }
    devices.sort_by_key(|d| (d.blocked, !d.is_me, d.name.to_lowercase(), d.mac.clone()));
    devices
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fields(value: Value) -> Fields {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn parses_the_mixed_types_seen_live() {
        let mut s = RouterState::default();
        apply_live(
            &mut s,
            &fields(json!({
                "network_type": "LTE", "wan_lte_ca": "ca_activated", "network_signalbar": 4,
                "network_lte_rsrp": "-97", "ppp_status": "ipv4_ipv6_connected",
                "battery_vol_percent": "53", "battery_charging": "1",
                "flux_realtime_rx_thrpt": 142945, "mc_modem_main_state": "modem_init_complete"
            })),
        );
        assert_eq!(
            (s.network.as_str(), s.network_detail.as_str()),
            ("4G+", "LTE")
        );
        assert_eq!((s.bars, s.signal_dbm), (4, Some(-97)));
        assert_eq!((s.battery, s.charge), (Some(53), Charge::Charging));
        assert_eq!(s.mobile_data, MobileData::On);
        assert_eq!(s.down_rate, 142945.0);
        assert_eq!(s.sim_problem, None);
    }

    #[test]
    fn missing_values_do_not_become_facts() {
        let mut s = RouterState::default();
        apply_live(&mut s, &Fields::new());
        apply_settings(&mut s, &Fields::new());
        assert!(!s.has_service);
        assert_eq!((s.battery, s.signal_dbm, s.mode), (None, None, None));
        assert_eq!((s.limit_gb, s.battery_protection), (None, None));
    }

    #[test]
    fn limit_shows_only_when_switched_on() {
        let settings = |switch: Value, size: &str| {
            let mut s = RouterState::default();
            apply_settings(
                &mut s,
                &fields(json!({
                    "flux_data_volume_limit_switch": switch, "flux_data_volume_limit_unit": "data",
                    "flux_data_volume_limit_size": size, "flux_data_volume_alert_percent": "80"
                })),
            );
            (s.limit_gb, s.warn_percent)
        };
        assert_eq!(settings(json!(0), "200_1024"), (None, 80));
        assert_eq!(settings(json!("1"), "200_1024"), (Some(200.0), 80));
        assert_eq!(settings(json!(1), "512_1"), (Some(0.5), 80));
        assert_eq!(settings(json!(1), "2_1048576"), (Some(2048.0), 80));
        assert_eq!(settings(json!(1), "junk"), (None, 80));
    }

    #[test]
    fn modes_round_trip() {
        for mode in NetworkMode::ALL {
            assert_eq!(mode_from_router(mode_to_router(mode)), Some(mode));
        }
        assert_eq!(mode_from_router("Only_WCDMA"), None);
    }

    #[test]
    fn access_list_keeps_names_next_to_their_mac() {
        let list = AccessList::parse(&fields(json!({
            "AclMode": "2", "BlackMacList": "AA:01;AA:02;AA:03;", "BlackNameList": "One;;Three;",
            "WhiteMacList": "", "WhiteNameList": ""
        })));
        assert_eq!(list.blocked[1], ("AA:02".into(), "".into()));
        assert_eq!(list.macs(), "AA:01;AA:02;AA:03;");
        assert_eq!(list.names(), "One;;Three;");
        assert!(list.contains("aa:03"));
    }

    #[test]
    fn merges_connected_named_and_blocked_devices() {
        let stations = fields(json!({"station_list": [
            {"mac_addr": "AA:01", "hostname": "host", "ip_addr": "10.0.0.2"},
            {"mac_addr": "AA:02", "hostname": "", "ip_addr": "10.0.0.3", "DLSpeed": "2048"}
        ]}));
        let names = fields(json!({"devices": [{"mac": "aa:01", "hostname": "Laptop"}]}));
        let mut access = AccessList {
            mode: "2".into(),
            blocked: vec![("AA:09".into(), "Old phone".into())],
            ..AccessList::default()
        };
        let devices = parse_devices(&stations, &names, &access, &["10.0.0.2".into()]);
        let names_seen: Vec<_> = devices.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names_seen, ["Laptop", "Unknown", "Old phone"]);
        assert!(devices[0].is_me && !devices[1].is_me);
        assert_eq!(
            (devices[0].down_rate, devices[1].down_rate),
            (None, Some(2048.0))
        );
        assert!(devices[2].blocked);

        // With the block list inactive, nobody is blocked.
        access.mode = "0".into();
        assert_eq!(parse_devices(&stations, &names, &access, &[]).len(), 2);
    }
}

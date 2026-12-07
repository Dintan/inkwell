//! Wi-Fi management backend for Kindle (`wpa_cli` + `lipc`) with desktop simulator fallback.

#[cfg(any(target_os = "linux", test))]
use std::collections::HashMap;

/// A discovered Wi-Fi network entry returned by a scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal: i32,
    pub secured: bool,
    pub connected: bool,
    pub saved_id: Option<i32>,
}

/// Snapshot of current Wi-Fi radio state, active connection, and nearby networks.
#[derive(Debug, Clone, Default)]
pub struct WifiStatus {
    pub enabled: bool,
    pub connected_ssid: Option<String>,
    pub ip_addr: Option<String>,
    pub networks: Vec<WifiNetwork>,
    pub status_message: Option<String>,
}

/// Query current Wi-Fi connection status and scan results.
///
/// On Linux/Kindle, queries `wpa_cli -i wlan0` (with `lipc-get-prop` SSID fallback).
/// On non-Linux hosts (desktop simulator), returns a clean default status.
pub fn query_wifi_status(enabled: bool, trigger_scan: bool) -> WifiStatus {
    #[cfg(target_os = "linux")]
    {
        query_wifi_status_linux(enabled, trigger_scan)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = trigger_scan;
        WifiStatus {
            enabled,
            ..Default::default()
        }
    }
}

/// Connect to a Wi-Fi network by SSID, optional password, and optional saved `wpa_supplicant` ID.
///
/// On Linux/Kindle, configures and selects the network via `wpa_cli -i wlan0` and ensures
/// `com.lab126.wifid` is enabled. On non-Linux hosts, returns a simulated success message.
pub fn connect_wifi_network(
    ssid: &str,
    password: Option<&str>,
    saved_id: Option<i32>,
) -> Result<String, String> {
    #[cfg(target_os = "linux")]
    {
        connect_wifi_network_linux(ssid, password, saved_id)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (password, saved_id);
        Ok(format!("Connected to {ssid} (sim)"))
    }
}

#[cfg(target_os = "linux")]
fn run_cmd_stdout(program: &str, args: &[&str]) -> Result<String, String> {
    let output = std::process::Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("Failed to run `{program}`: {e}"))?;

    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        Err(format!("`{program}` failed: {detail}"))
    }
}

#[cfg(target_os = "linux")]
fn run_wpa_cli(args: &[&str]) -> Result<String, String> {
    let mut full_args = Vec::with_capacity(args.len() + 2);
    full_args.push("-i");
    full_args.push("wlan0");
    full_args.extend_from_slice(args);
    run_cmd_stdout("wpa_cli", &full_args)
}

#[cfg(target_os = "linux")]
fn query_wifi_status_linux(enabled: bool, trigger_scan: bool) -> WifiStatus {
    if !enabled {
        return WifiStatus {
            enabled: false,
            ..Default::default()
        };
    }

    let (mut connected_ssid, ip_addr) = match run_wpa_cli(&["status"]) {
        Ok(out) => parse_wpa_status(&out),
        Err(_) => (None, None),
    };

    if connected_ssid.is_none() {
        if let Ok(essid) = run_cmd_stdout("lipc-get-prop", &["com.lab126.wifid", "currentEssid"]) {
            let trimmed = essid.trim();
            if !trimmed.is_empty() {
                connected_ssid = Some(trimmed.to_string());
            }
        }
    }

    let saved_map = match run_wpa_cli(&["list_networks"]) {
        Ok(out) => parse_saved_networks(&out),
        Err(_) => HashMap::new(),
    };

    if trigger_scan {
        let _ = run_wpa_cli(&["scan"]);
        std::thread::sleep(std::time::Duration::from_millis(400));
    }

    let (networks, status_message) = match run_wpa_cli(&["scan_results"]) {
        Ok(out) => (
            parse_scan_results(&out, connected_ssid.as_deref(), &saved_map),
            None,
        ),
        Err(err) => (Vec::new(), Some(err)),
    };

    WifiStatus {
        enabled: true,
        connected_ssid,
        ip_addr,
        networks,
        status_message,
    }
}

#[cfg(target_os = "linux")]
fn connect_wifi_network_linux(
    ssid: &str,
    password: Option<&str>,
    saved_id: Option<i32>,
) -> Result<String, String> {
    // Best-effort ensure Kindle's Wi-Fi daemon is enabled.
    let _ = run_cmd_stdout("lipc-set-prop", &["com.lab126.wifid", "enable", "1"]);

    if let (Some(id), None) = (saved_id, password) {
        let id_str = id.to_string();
        run_wpa_cli(&["enable_network", &id_str])?;
        run_wpa_cli(&["select_network", &id_str])?;
        let _ = run_wpa_cli(&["reassociate"]);
        return Ok(format!("Connecting to {ssid}..."));
    }

    let add_out = run_wpa_cli(&["add_network"])?;
    let id = parse_added_network_id(&add_out)
        .ok_or_else(|| format!("Unexpected `wpa_cli add_network` output: {}", add_out.trim()))?;
    let id_str = id.to_string();

    let quoted_ssid = format!("\"{}\"", escape_wpa_quoted(ssid));
    run_wpa_cli(&["set_network", &id_str, "ssid", &quoted_ssid])?;

    if let Some(p) = password.filter(|p| !p.is_empty()) {
        let quoted_psk = format!("\"{}\"", escape_wpa_quoted(p));
        run_wpa_cli(&["set_network", &id_str, "psk", &quoted_psk])?;
    } else {
        run_wpa_cli(&["set_network", &id_str, "key_mgmt", "NONE"])?;
    }

    run_wpa_cli(&["enable_network", &id_str])?;
    run_wpa_cli(&["select_network", &id_str])?;
    let _ = run_wpa_cli(&["save_config"]);
    let _ = run_wpa_cli(&["reassociate"]);

    Ok(format!("Connecting to {ssid}..."))
}

#[cfg(any(target_os = "linux", test))]
fn escape_wpa_quoted(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        if ch == '\\' || ch == '"' {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

#[cfg(any(target_os = "linux", test))]
fn parse_added_network_id(output: &str) -> Option<i32> {
    output
        .lines()
        .rev()
        .find_map(|line| line.trim().parse::<i32>().ok())
}

#[cfg(any(target_os = "linux", test))]
fn parse_wpa_status(output: &str) -> (Option<String>, Option<String>) {
    let mut ssid = None;
    let mut ip_addr = None;
    for line in output.lines() {
        if let Some(val) = line.strip_prefix("ssid=") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                ssid = Some(trimmed.to_string());
            }
        } else if let Some(val) = line.strip_prefix("ip_address=") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                ip_addr = Some(trimmed.to_string());
            }
        }
    }
    (ssid, ip_addr)
}

#[cfg(any(target_os = "linux", test))]
fn parse_saved_networks(output: &str) -> HashMap<String, i32> {
    let mut map = HashMap::new();
    for line in output.lines() {
        let mut parts = line.split('\t');
        let Some(id_str) = parts.next() else {
            continue;
        };
        let Some(ssid) = parts.next() else {
            continue;
        };
        if let Ok(id) = id_str.trim().parse::<i32>() {
            let ssid = ssid.trim();
            if !ssid.is_empty() {
                map.entry(ssid.to_string()).or_insert(id);
            }
        }
    }
    map
}

#[cfg(any(target_os = "linux", test))]
fn parse_scan_results(
    output: &str,
    connected_ssid: Option<&str>,
    saved_map: &HashMap<String, i32>,
) -> Vec<WifiNetwork> {
    let mut by_ssid: HashMap<String, WifiNetwork> = HashMap::new();

    for line in output.lines() {
        let mut parts = line.splitn(5, '\t');
        let Some(_bssid) = parts.next() else {
            continue;
        };
        let Some(_freq) = parts.next() else {
            continue;
        };
        let Some(signal_str) = parts.next() else {
            continue;
        };
        let Some(flags) = parts.next() else {
            continue;
        };
        let Some(raw_ssid) = parts.next() else {
            continue;
        };

        let ssid = raw_ssid.trim();
        if ssid.is_empty() || ssid.starts_with("\\x00") {
            continue;
        }
        let Ok(signal) = signal_str.trim().parse::<i32>() else {
            continue;
        };
        let flags_upper = flags.to_ascii_uppercase();
        let secured = flags_upper.contains("WPA") || flags_upper.contains("WEP");
        let connected = connected_ssid == Some(ssid);
        let saved_id = saved_map.get(ssid).copied();

        let entry = WifiNetwork {
            ssid: ssid.to_string(),
            signal,
            secured,
            connected,
            saved_id,
        };

        match by_ssid.get_mut(ssid) {
            Some(existing) => {
                if entry.signal > existing.signal {
                    *existing = entry;
                }
            }
            None => {
                by_ssid.insert(ssid.to_string(), entry);
            }
        }
    }

    let mut networks: Vec<WifiNetwork> = by_ssid.into_values().collect();
    networks.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| b.signal.cmp(&a.signal))
            .then_with(|| a.ssid.cmp(&b.ssid))
    });
    networks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_status_extracts_ssid_and_ip() {
        let sample = "\
bssid=aa:bb:cc:dd:ee:ff
freq=2437
ssid=ReadingRoom
wpa_state=COMPLETED
ip_address=192.168.1.42
";
        let (ssid, ip) = parse_wpa_status(sample);
        assert_eq!(ssid.as_deref(), Some("ReadingRoom"));
        assert_eq!(ip.as_deref(), Some("192.168.1.42"));
    }

    #[test]
    fn parse_scan_results_deduplicates_and_sorts() {
        let saved_out = "\
network id / ssid / bssid / flags
0\tReadingRoom\tany\t[CURRENT]
1\tCafeGuest\tany\t
";
        let saved = parse_saved_networks(saved_out);
        assert_eq!(saved.get("ReadingRoom"), Some(&0));
        assert_eq!(saved.get("CafeGuest"), Some(&1));

        let scan_out = "\
bssid / frequency / signal level / flags / ssid
11:22:33:44:55:66\t2412\t-78\t[WPA2-PSK-CCMP][ESS]\tReadingRoom
11:22:33:44:55:67\t5180\t-62\t[WPA2-PSK-CCMP][ESS]\tReadingRoom
22:33:44:55:66:77\t2437\t-48\t[ESS]\tCafeGuest
33:44:55:66:77:88\t2462\t-55\t[WPA2-PSK-CCMP][ESS]\t
44:55:66:77:88:99\t2462\t-51\t[WEP][ESS]\t\\x00\\x00
";
        let nets = parse_scan_results(scan_out, Some("ReadingRoom"), &saved);
        assert_eq!(nets.len(), 2);
        // Connected network comes first even though CafeGuest has stronger RSSI.
        assert_eq!(nets[0].ssid, "ReadingRoom");
        assert_eq!(nets[0].signal, -62);
        assert!(nets[0].connected);
        assert!(nets[0].secured);
        assert_eq!(nets[0].saved_id, Some(0));

        assert_eq!(nets[1].ssid, "CafeGuest");
        assert_eq!(nets[1].signal, -48);
        assert!(!nets[1].connected);
        assert!(!nets[1].secured);
        assert_eq!(nets[1].saved_id, Some(1));
    }

    #[test]
    fn parse_added_network_id_handles_interface_banner() {
        assert_eq!(parse_added_network_id("Selected interface 'wlan0'\n3\n"), Some(3));
        assert_eq!(parse_added_network_id("0\n"), Some(0));
        assert_eq!(parse_added_network_id("FAIL\n"), None);
    }

    #[test]
    fn escape_wpa_quoted_escapes_quotes_and_backslashes() {
        assert_eq!(escape_wpa_quoted(r#"My"Wi\Fi"#), r#"My\"Wi\\Fi"#);
    }
}

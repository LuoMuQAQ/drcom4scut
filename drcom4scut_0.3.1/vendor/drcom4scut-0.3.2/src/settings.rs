use chrono::NaiveTime;
#[cfg(feature = "cli")]
use clap::ArgMatches;
use config::{Config, FileFormat, Value};
use log::error;
use pnet_base::MacAddr;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::str::FromStr;

#[cfg(feature = "cli")]
fn get_matches() -> ArgMatches {
    use clap::*;
    command!(crate_name!())
        .version(crate_version!())
        .author(crate_authors!())
        .about(crate_description!())
        .args(&[
            arg!(-c --config <config> "Path to config file.").default_value("config.yml"),
            arg!(-D --debug "Enable debug mode.").action(ArgAction::SetTrue),
            arg!(-m --mac <mac> "Ethernet Device MAC address.").required(false),
            arg!(-i --ip <ip> "IP address of the selected Ethernet Device.").required(false),
            arg!(-u --username <username> "Username to authorize.").required(false),
            arg!(-p --password <password> "Password to authorize.").required(false),
            arg!(-H --host <host> "Host to connect UDP server. Default value is 's.scut.edu.cn'.").required(false),
            arg!(-N --hostname <hostname> "Default value is current computer host name.").required(false),
            arg!(-t --time <time> "Time to reconnect automatically after you are not allowed to access Internet. Default value is 7:00.").required(false),
        ])
        .get_matches()
}

const DEFAULT_CONFIG_FILE: &str = include_str!("default_config.yml");

#[derive(Hash, PartialEq, Eq, Clone)]
pub struct Settings {
    pub mac: Option<MacAddr>,
    pub ip: Option<IpAddr>,
    pub username: String,
    pub password: String,
    pub dns: Vec<SocketAddr>,
    pub host: String,
    pub hostname: String,
    pub time: NaiveTime,
    pub reconnect: u64,
    pub heartbeat: Heartbeat,
    pub retry: Retry,
    pub data: Data,
    #[cfg(feature = "log4rs")]
    pub log: Log,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            mac: None,
            ip: None,
            username: String::new(),
            password: String::new(),
            dns: Vec::new(),
            host: String::from("s.scut.edu.cn"),
            hostname: String::new(),
            time: NaiveTime::from_hms_opt(7, 0, 0).unwrap(),
            reconnect: 15,
            heartbeat: Heartbeat::default(),
            retry: Retry::default(),
            data: Data::default(),
            #[cfg(feature = "log4rs")]
            log: Log::default(),
        }
    }
}

#[derive(Debug, Hash, PartialEq, Eq, Clone)]
pub struct Heartbeat {
    pub eap_timeout: i32,
    pub udp_timeout: i32,
}

impl Default for Heartbeat {
    fn default() -> Self {
        Heartbeat {
            eap_timeout: 60,
            udp_timeout: 12,
        }
    }
}

#[derive(Debug, Hash, PartialEq, Eq, Clone)]
pub struct Retry {
    pub count: i32,
    pub interval: i32,
}

impl Default for Retry {
    fn default() -> Self {
        Retry {
            count: 2,
            interval: 5000,
        }
    }
}

#[cfg(feature = "log4rs")]
#[derive(Debug, Hash, PartialEq, Eq, Clone)]
pub struct Log {
    pub enable_console: bool,
    pub enable_file: bool,
    pub file_directory: String,
    pub level_filter: log::LevelFilter,
}

#[cfg(feature = "log4rs")]
impl Default for Log {
    fn default() -> Self {
        Log {
            enable_console: true,
            enable_file: true,
            file_directory: String::from("./logs"),
            level_filter: log::LevelFilter::Info,
        }
    }
}

#[derive(Debug, Hash, PartialEq, Eq, Clone, Default)]
pub struct Data {
    pub response_identity: ResponseIdentity,
    pub response_md5_challenge: ResponseMd5Challenge,
    pub misc_info: MiscInfo,
}

#[derive(Debug, Hash, PartialEq, Eq, Clone)]
pub struct ResponseIdentity {
    pub unknown: Vec<u8>,
}

impl Default for ResponseIdentity {
    fn default() -> Self {
        ResponseIdentity {
            unknown: hex::decode("0044610000").unwrap(),
        }
    }
}

#[derive(Debug, Hash, PartialEq, Eq, Clone)]
pub struct ResponseMd5Challenge {
    pub unknown: Vec<u8>,
}

impl Default for ResponseMd5Challenge {
    fn default() -> Self {
        ResponseMd5Challenge {
            unknown: hex::decode("0044612a00").unwrap(),
        }
    }
}

#[derive(Debug, Hash, PartialEq, Eq, Clone)]
pub struct MiscInfo {
    pub unknown1: Vec<u8>,
    pub cks32_param: Vec<u8>,
    pub unknown2: Vec<u8>,
    pub os_major: Vec<u8>,
    pub os_minor: Vec<u8>,
    pub os_build: Vec<u8>,
    pub os_unknown: Vec<u8>,
    pub version: Vec<u8>,
    pub hash: String,
}

impl Default for MiscInfo {
    fn default() -> Self {
        MiscInfo {
            unknown1: hex::decode("0222002a").unwrap(),
            cks32_param: hex::decode("c72f3101").unwrap(),
            unknown2: hex::decode("94000000").unwrap(),
            os_major: hex::decode("06000000").unwrap(),
            os_minor: hex::decode("02000000").unwrap(),
            os_build: hex::decode("f0230000").unwrap(),
            os_unknown: hex::decode("02000000").unwrap(),
            version: hex::decode("4472434f4d0096022a").unwrap(),
            hash: String::from("4eb81fc048a5585b7dfe1783155241a328b103c6"),
        }
    }
}

fn get_str_from_map(map: &HashMap<String, Value>, k: &str) -> Option<String> {
    map.get(k)?.to_owned().into_string().ok()
}

fn get_int_from_map(map: &HashMap<String, Value>, k: &str) -> Option<i64> {
    map.get(k)?.to_owned().into_int().ok()
}

#[cfg(feature = "log4rs")]
fn get_bool_from_map(map: &HashMap<String, Value>, k: &str) -> Option<bool> {
    map.get(k)?.to_owned().into_bool().ok()
}

fn get_map_from_map(map: &HashMap<String, Value>, k: &str) -> Option<HashMap<String, Value>> {
    map.get(k)?.to_owned().into_table().ok()
}

fn get_str(overrides: &HashMap<String, String>, cfg: &Config, key: &str) -> Option<String> {
    overrides
        .get(key)
        .cloned()
        .or_else(|| cfg.get_string(key).ok())
        .filter(|s| !s.trim().is_empty())
}

/// Capacity of the UDP MiscInfo username field, measured in UTF-8 bytes.
pub const MAX_USERNAME_BYTES: usize = 25;

pub fn validate_credentials(username: &str, password: &str) -> Result<(), &'static str> {
    if username.trim().is_empty() {
        return Err("请填写学号");
    }
    if username.len() > MAX_USERNAME_BYTES {
        return Err("学号的 UTF-8 编码不能超过 25 字节");
    }
    if password.trim().is_empty() {
        return Err("请填写密码");
    }
    if password.len() > 1024 {
        return Err("密码长度超限");
    }
    Ok(())
}

#[test]
fn username_limit_is_encoded_bytes_and_not_password_limit() {
    for length in [24, 25] {
        assert!(validate_credentials(&"a".repeat(length), &"p".repeat(26)).is_ok());
    }
    assert!(validate_credentials(&"a".repeat(26), "p").is_err());
    assert!(validate_credentials(&format!("{}a", "中".repeat(8)), "p").is_ok());
    assert!(validate_credentials(&format!("{}aa", "中".repeat(8)), "p").is_err());
    assert!(validate_credentials("", "p").is_err());
    assert!(validate_credentials("a", "  ").is_err());
}

impl Settings {
    pub fn read_config(
        path: &Path,
        overrides: &HashMap<String, String>,
    ) -> Result<Self, &'static str> {
        if !path.exists() {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|_| "无法创建配置目录")?;
            }
            std::fs::write(path, DEFAULT_CONFIG_FILE).map_err(|_| "无法创建配置文件")?;
        }
        let text = std::fs::read_to_string(path).map_err(|_| "无法读取配置文件")?;
        let cfg = Config::builder()
            .add_source(config::File::from_str(
                DEFAULT_CONFIG_FILE,
                FileFormat::Yaml,
            ))
            .add_source(config::File::from_str(&text, FileFormat::Yaml))
            .build()
            .map_err(|_| "配置 YAML 格式错误")?;
        let mut settings = Settings::default();
        if let Some(s) = get_str(overrides, &cfg, "mac") {
            settings.mac = Some(MacAddr::from_str(&s).map_err(|_| "网卡 MAC 格式错误")?);
        }
        if let Some(s) = get_str(overrides, &cfg, "ip") {
            settings.ip = Some(IpAddr::from_str(&s).map_err(|_| "IP 格式错误")?);
        }
        settings.username = get_str(overrides, &cfg, "username").ok_or("请填写学号")?;
        settings.password = get_str(overrides, &cfg, "password").ok_or("请填写密码")?;
        validate_credentials(&settings.username, &settings.password)?;
        if let Ok(vs) = cfg.get_array("dns") {
            for v in vs {
                let mut s = v.into_string().map_err(|_| "DNS 格式错误")?;
                if (s.contains(']') && !s.contains("]:")) || !s.contains(':') {
                    s += ":53";
                }
                let x = SocketAddr::from_str(&s).map_err(|_| "DNS 地址格式错误")?;
                if !settings.dns.contains(&x) {
                    settings.dns.push(x);
                }
            }
        }

        if let Some(s) = get_str(overrides, &cfg, "host") {
            settings.host = s;
        }

        settings.hostname = get_str(overrides, &cfg, "hostname").unwrap_or_else(|| {
            hostname::get()
                .ok()
                .map(|h| h.to_string_lossy().into_owned())
                .unwrap_or_default()
        });

        if let Some(s) = get_str(overrides, &cfg, "time") {
            settings.time =
                NaiveTime::parse_from_str(&s, "%H:%M").map_err(|_| "恢复时间格式错误")?;
        }

        if let Some(x) = cfg
            .get_int("reconnect")
            .ok()
            .and_then(|x| u64::try_from(x).ok())
        {
            settings.reconnect = x;
        }

        if let Ok(map) = cfg.get_table("heartbeat") {
            if let Some(x) = get_int_from_map(&map, "eap_timeout") {
                settings.heartbeat.eap_timeout = x as i32;
            }
            if let Some(x) = get_int_from_map(&map, "udp_timeout") {
                settings.heartbeat.udp_timeout = x as i32;
            }
        }

        if let Ok(map) = cfg.get_table("retry") {
            if let Some(x) = get_int_from_map(&map, "count") {
                settings.retry.count = x as i32;
            }
            if let Some(x) = get_int_from_map(&map, "interval") {
                settings.retry.interval = x as i32;
            }
        }

        #[cfg(feature = "log4rs")]
        if settings.log.level_filter != log::LevelFilter::Off
            && let Ok(map) = cfg.get_table("log")
        {
            if let Some(x) = get_bool_from_map(&map, "enable_console") {
                settings.log.enable_console = x;
            }
            if let Some(x) = get_bool_from_map(&map, "enable_file") {
                settings.log.enable_file = x;
            }
            if let Some(x) = get_str_from_map(&map, "file_directory") {
                settings.log.file_directory = x;
            }
            if let Some(Ok(level_filter)) = get_str_from_map(&map, "level")
                .map(|x| log::LevelFilter::from_str(x.to_ascii_uppercase().as_str()))
            {
                settings.log.level_filter = level_filter;
            }
        }

        if let Ok(data) = cfg.get_table("data") {
            if let Some(map) = get_map_from_map(&data, "response_identity")
                && let Some(s) = get_str_from_map(&map, "unknown")
            {
                if let Ok(v) = hex::decode(s) {
                    settings.data.response_identity.unknown = v;
                } else {
                    error!("Invalid config: data.response_identity.unknown! Default value instead.")
                }
            }
            if let Some(map) = get_map_from_map(&data, "response_md5_challenge")
                && let Some(s) = get_str_from_map(&map, "unknown")
            {
                if let Ok(v) = hex::decode(s) {
                    settings.data.response_md5_challenge.unknown = v;
                } else {
                    error!(
                        "Invalid config: data.response_md5_challenge.unknown! Default value instead."
                    )
                }
            }
            if let Some(map) = get_map_from_map(&data, "misc_info") {
                if let Some(s) = get_str_from_map(&map, "unknown1") {
                    if let Ok(v) = hex::decode(s) {
                        settings.data.misc_info.unknown1 = v;
                    } else {
                        error!("Invalid config: data.misc_info.unknown1! Default value instead.")
                    }
                }
                if let Some(s) = get_str_from_map(&map, "cks32_param") {
                    if let Ok(v) = hex::decode(s) {
                        settings.data.misc_info.cks32_param = v;
                    } else {
                        error!("Invalid config: data.misc_info.cks32_param! Default value instead.")
                    }
                }
                if let Some(s) = get_str_from_map(&map, "unknown2") {
                    if let Ok(v) = hex::decode(s) {
                        settings.data.misc_info.unknown2 = v;
                    } else {
                        error!("Invalid config: data.misc_info.unknown2! Default value instead.")
                    }
                }
                if let Some(s) = get_str_from_map(&map, "os_major") {
                    if let Ok(v) = hex::decode(s) {
                        settings.data.misc_info.os_major = v;
                    } else {
                        error!("Invalid config: data.misc_info.os_major! Default value instead.")
                    }
                }
                if let Some(s) = get_str_from_map(&map, "os_minor") {
                    if let Ok(v) = hex::decode(s) {
                        settings.data.misc_info.os_minor = v;
                    } else {
                        error!("Invalid config: data.misc_info.os_minor! Default value instead.")
                    }
                }
                if let Some(s) = get_str_from_map(&map, "os_build") {
                    if let Ok(v) = hex::decode(s) {
                        settings.data.misc_info.os_build = v;
                    } else {
                        error!("Invalid config: data.misc_info.os_build! Default value instead.")
                    }
                }
                if let Some(s) = get_str_from_map(&map, "os_unknown") {
                    if let Ok(v) = hex::decode(s) {
                        settings.data.misc_info.os_unknown = v;
                    } else {
                        error!("Invalid config: data.misc_info.os_unknown! Default value instead.")
                    }
                }
                if let Some(s) = get_str_from_map(&map, "version") {
                    if let Ok(v) = hex::decode(s) {
                        settings.data.misc_info.version = v;
                    } else {
                        error!("Invalid config: data.misc_info.version! Default value instead.")
                    }
                }
                if let Some(s) = get_str_from_map(&map, "hash") {
                    settings.data.misc_info.hash = s;
                }
            }
        }
        // Clamp dangerous values: zero/negative timings turn retry loops
        // into 100% CPU hot loops, and negative counts wrap when cast.
        if settings.reconnect == 0 {
            error!("Invalid config: reconnect must be >= 1, fallback to 1.");
            settings.reconnect = 1;
        }
        if settings.retry.count < 0 {
            error!("Invalid config: retry.count must be >= 0, fallback to 2.");
            settings.retry.count = 2;
        }
        if settings.retry.interval < 1 {
            error!("Invalid config: retry.interval must be >= 1, fallback to 5000.");
            settings.retry.interval = 5000;
        }
        if settings.heartbeat.eap_timeout < 1 {
            error!("Invalid config: heartbeat.eap_timeout must be >= 1, fallback to 60.");
            settings.heartbeat.eap_timeout = 60;
        }
        if settings.heartbeat.udp_timeout < 1 {
            error!("Invalid config: heartbeat.udp_timeout must be >= 1, fallback to 12.");
            settings.heartbeat.udp_timeout = 12;
        }
        let fixed = &settings.data.misc_info;
        if [
            &fixed.unknown1,
            &fixed.cks32_param,
            &fixed.unknown2,
            &fixed.os_major,
            &fixed.os_minor,
            &fixed.os_build,
            &fixed.os_unknown,
        ]
        .iter()
        .any(|field| field.len() != 4)
            || fixed.version.len() > 64
            || fixed.hash.len() > 64
            || settings.data.response_identity.unknown.len() > 1024
            || settings.data.response_md5_challenge.unknown.len() > 1024
        {
            return Err("认证报文配置字段长度无效");
        }
        Ok(settings)
    }
}

#[cfg(feature = "cli")]
pub fn cli_settings() -> Result<(Settings, bool), &'static str> {
    let matches = get_matches();
    let mut overrides = HashMap::new();
    for key in [
        "mac", "ip", "username", "password", "host", "hostname", "time",
    ] {
        if let Some(value) = matches.get_one::<String>(key) {
            overrides.insert(key.to_owned(), value.clone());
        }
    }
    for (key, env) in [
        ("username", "DRCOM_USERNAME"),
        ("password", "DRCOM_PASSWORD"),
    ] {
        if let Ok(value) = std::env::var(env) {
            overrides.entry(key.into()).or_insert(value);
        }
    }
    let path = Path::new(matches.get_one::<String>("config").unwrap());
    Ok((
        Settings::read_config(path, &overrides)?,
        matches.get_flag("debug"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_credentials_and_unicode_path_are_session_local() {
        let dir = std::env::temp_dir().join(format!("drcom config 中文 {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.yml");
        std::fs::write(
            &path,
            "username: yaml-user\npassword: yaml-password\nreconnect: 5\n",
        )
        .unwrap();
        let make = |name: &str| {
            HashMap::from([
                ("username".into(), name.into()),
                ("password".into(), "sentinel-test-only".into()),
            ])
        };
        let a = Settings::read_config(&path, &make("first")).unwrap();
        let b = Settings::read_config(&path, &make("second")).unwrap();
        assert!(a.username == "first" && b.username == "second" && a.reconnect == 5);
        assert_eq!(a.dns.len(), 4);
        let mut missing = make("third");
        missing.insert("password".into(), String::new());
        assert!(Settings::read_config(&path, &missing).is_err());
        std::fs::write(&path, "password: [broken").unwrap();
        assert!(Settings::read_config(&path, &make("third")).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

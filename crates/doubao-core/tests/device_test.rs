//! 设备信息、握手 URL 与请求头测试。

use doubao_core::config::BridgeConfig;
use doubao_core::device::{DeviceInfo, build_headers, build_url, resolve_device, system_info};

fn sample_device() -> DeviceInfo {
    DeviceInfo {
        device_id: "1234567890123456".to_string(),
        device_brand: "LENOVO".to_string(),
        device_model: "ThinkPad X1".to_string(),
        os_version: "10.0.26200".to_string(),
        region: "CN".to_string(),
        screen_width: 1920,
        screen_height: 1080,
    }
}

#[test]
fn build_url_matches_protocol_query_order_and_encoding() {
    let url = build_url(&sample_device());
    let expected = "wss://frontier-audio-ime-ws.doubao.com/ocean/api/v1/ws?aid=685343&app_name=ImeService&app_version=1.1.3&cellularProvider=&channel=release&device_brand=LENOVO&device_id=1234567890123456&device_model=ThinkPad+X1&device_platform=windows&device_type=Windows&os=windows&os_version=10.0.26200&region=CN&screen_height=1080&screen_width=1920&version_name=1.1.3";
    assert_eq!(url, expected);

    let keys: Vec<&str> = url
        .split_once('?')
        .unwrap()
        .1
        .split('&')
        .map(|pair| pair.split_once('=').unwrap().0)
        .collect();
    assert_eq!(keys.len(), 16);
    let mut sorted = keys.clone();
    sorted.sort_unstable();
    assert_eq!(keys, sorted);
}

#[test]
fn build_url_percent_encodes_like_python_urlencode() {
    let mut dev = sample_device();
    dev.device_brand = "联想 A/B".to_string();
    dev.device_model = "a+b?c&d=e~f.g_h-i".to_string();
    let url = build_url(&dev);
    assert!(url.contains("device_brand=%E8%81%94%E6%83%B3+A%2FB"));
    assert!(url.contains("device_model=a%2Bb%3Fc%26d%3De~f.g_h-i"));
}

#[test]
fn build_headers_matches_protocol() {
    let headers = build_headers(&sample_device());
    assert_eq!(
        headers,
        vec![
            ("proto-version".to_string(), "v2".to_string()),
            ("sdk-version".to_string(), "2".to_string()),
            ("x-custom-keepalive".to_string(), "true".to_string()),
            ("x-keepalive-interval".to_string(), "3".to_string()),
            ("x-keepalive-timeout".to_string(), "3600".to_string()),
            ("x-tt-e-k".to_string(), "1234567890123456+W".to_string()),
        ]
    );
}

#[test]
fn system_info_returns_non_empty_defaults_or_registry_values() {
    let info = system_info();
    assert!(info.device_id.is_empty());
    assert!(!info.device_brand.is_empty());
    assert!(!info.device_model.is_empty());
    assert!(!info.os_version.is_empty());
    assert!(!info.region.is_empty());
    assert_eq!(info.screen_width, 1920);
    assert_eq!(info.screen_height, 1080);
}

#[test]
fn resolve_device_prefers_config_then_system() {
    let sys = system_info();
    let cfg = BridgeConfig {
        device_id: "1234567890123456".to_string(),
        device_brand: "BrandX".to_string(),
        device_model: "ModelY".to_string(),
        os_version: "9.9.9".to_string(),
        region: "US".to_string(),
        screen_width: 800,
        screen_height: 600,
        ..BridgeConfig::default()
    };
    let dev = resolve_device(&cfg).unwrap();
    assert_eq!(dev.device_id, "1234567890123456");
    assert_eq!(dev.device_brand, "BrandX");
    assert_eq!(dev.device_model, "ModelY");
    assert_eq!(dev.os_version, "9.9.9");
    assert_eq!(dev.region, "US");
    assert_eq!(dev.screen_width, 800);
    assert_eq!(dev.screen_height, 600);

    let cfg = BridgeConfig {
        device_id: "1234567890123456".to_string(),
        device_brand: String::new(),
        device_model: String::new(),
        os_version: String::new(),
        region: String::new(),
        screen_width: 0,
        screen_height: 0,
        ..BridgeConfig::default()
    };
    let dev = resolve_device(&cfg).unwrap();
    assert_eq!(dev.device_brand, sys.device_brand);
    assert_eq!(dev.device_model, sys.device_model);
    assert_eq!(dev.os_version, sys.os_version);
    assert_eq!(dev.region, sys.region);
    assert_eq!(dev.screen_width, sys.screen_width);
    assert_eq!(dev.screen_height, sys.screen_height);
}

#[test]
fn resolve_device_rejects_non_numeric_config_device_id() {
    let cfg = BridgeConfig {
        device_id: "cfg-device".to_string(),
        ..BridgeConfig::default()
    };
    let err = resolve_device(&cfg).expect_err("非数字 device_id 应被拒");
    assert!(err.to_string().contains("device_id"), "err={err}");
}

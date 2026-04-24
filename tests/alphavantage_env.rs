use backtesting_v6::data_layer::{
    API_KEY_ENV, API_KEY_ENV_ALIAS, AlphaVantageClient, DataType, IntradayInterval,
    IntradayOptions, OutputSize,
};

fn load_expected_api_key() -> String {
    std::env::var(API_KEY_ENV)
        .or_else(|_| std::env::var(API_KEY_ENV_ALIAS))
        .expect("expected Alpha Vantage API key in test environment")
}

fn has_api_key() -> bool {
    std::env::var(API_KEY_ENV).is_ok() || std::env::var(API_KEY_ENV_ALIAS).is_ok()
}

#[test]
fn from_env_uses_configured_api_key() {
    if !has_api_key() {
        return;
    }

    let expected_api_key = load_expected_api_key();
    let client = AlphaVantageClient::from_env().expect("client should load API key from env");

    let endpoint = client.market_status();
    let api_key_param = endpoint
        .params()
        .iter()
        .find(|(key, _)| key == "apikey")
        .expect("apikey param should be present");

    assert_eq!(api_key_param.1, expected_api_key);
}

#[test]
fn env_backed_client_builds_intraday_request_with_expected_params() {
    if !has_api_key() {
        return;
    }

    let client = AlphaVantageClient::from_env().expect("client should load API key from env");

    let endpoint = client.time_series_intraday(
        "MSFT",
        IntradayInterval::FiveMinutes,
        IntradayOptions {
            output_size: Some(OutputSize::Compact),
            datatype: Some(DataType::Json),
            ..Default::default()
        },
    );

    let params = endpoint.params();

    assert!(params.contains(&(
        String::from("function"),
        String::from("TIME_SERIES_INTRADAY")
    )));
    assert!(params.contains(&(String::from("symbol"), String::from("MSFT"))));
    assert!(params.contains(&(String::from("interval"), String::from("5min"))));
    assert!(params.contains(&(String::from("outputsize"), String::from("compact"))));
    assert!(params.contains(&(String::from("datatype"), String::from("json"))));
    assert!(params.iter().any(|(key, _)| key == "apikey"));
}

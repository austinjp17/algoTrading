//! Alpha Vantage endpoint builders.
//!
//! The module builds request URLs and reads an API key from `ALPHAVANTAGE_API_KEY`
//! or `ALPHA_VANTAGE_API_KEY`. It does not execute HTTP requests, which keeps the
//! data layer independent of a specific async runtime or HTTP client.

use std::collections::VecDeque;
use std::env;
use std::error::Error;
use std::fmt;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use reqwest::blocking::Client as HttpClient;

use crate::market::{Asset, Bar, MarketDataError, MarketDataSource, PriceSeries, TimeFrame};

/// Default Alpha Vantage query API base URL.
pub const DEFAULT_BASE_URL: &str = "https://www.alphavantage.co/query";
/// Primary environment variable checked by `AlphaVantageClient::from_env`.
pub const API_KEY_ENV: &str = "ALPHAVANTAGE_API_KEY";
/// Secondary environment variable checked by `AlphaVantageClient::from_env`.
pub const API_KEY_ENV_ALIAS: &str = "ALPHA_VANTAGE_API_KEY";
/// Environment variable that overrides the per-minute live request limit.
pub const CALLS_PER_MINUTE_ENV: &str = "CPM";
/// Environment variable that overrides the per-second live request limit.
pub const CALLS_PER_SECOND_ENV: &str = "CPS";
/// Environment variable that enables verbose live-response debug logging.
pub const LIVE_DEBUG_ENV: &str = "ALPHAVANTAGE_DEBUG";
/// Default live request cap per minute.
pub const DEFAULT_CALLS_PER_MINUTE: usize = 20;
/// Default live request cap per second.
pub const DEFAULT_CALLS_PER_SECOND: usize = 5;

/// Errors returned while configuring Alpha Vantage access.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AlphaVantageError {
    /// No API key was available in a supported environment variable.
    MissingApiKey { env_vars: [&'static str; 2] },
}

impl fmt::Display for AlphaVantageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingApiKey { env_vars } => write!(
                f,
                "missing Alpha Vantage API key; set {} or {}",
                env_vars[0], env_vars[1]
            ),
        }
    }
}

impl Error for AlphaVantageError {}

/// A complete Alpha Vantage request endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlphaVantageEndpoint {
    base_url: String,
    params: Vec<(String, String)>,
}

impl AlphaVantageEndpoint {
    /// Creates an endpoint from a base URL and raw query parameters.
    pub fn new(base_url: impl Into<String>, params: Vec<(String, String)>) -> Self {
        Self {
            base_url: base_url.into(),
            params,
        }
    }

    /// Returns the unencoded query parameter pairs in request order.
    pub fn params(&self) -> &[(String, String)] {
        &self.params
    }

    /// Returns the fully encoded query URL.
    pub fn url(&self) -> String {
        let query = self
            .params
            .iter()
            .map(|(key, value)| format!("{}={}", encode_query(key), encode_query(value)))
            .collect::<Vec<_>>()
            .join("&");

        format!("{}?{}", self.base_url, query)
    }
}

impl fmt::Display for AlphaVantageEndpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.url())
    }
}

/// Alpha Vantage endpoint builder with an API key attached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlphaVantageClient {
    api_key: String,
    base_url: String,
}

impl AlphaVantageClient {
    /// Creates a client from an explicit API key.
    pub fn new(api_key: impl Into<String>) -> Self {
        Self {
            api_key: api_key.into(),
            base_url: DEFAULT_BASE_URL.to_string(),
        }
    }

    /// Creates a client from `ALPHAVANTAGE_API_KEY` or `ALPHA_VANTAGE_API_KEY`.
    pub fn from_env() -> Result<Self, AlphaVantageError> {
        let api_key = env::var(API_KEY_ENV)
            .or_else(|_| env::var(API_KEY_ENV_ALIAS))
            .map_err(|_| AlphaVantageError::MissingApiKey {
                env_vars: [API_KEY_ENV, API_KEY_ENV_ALIAS],
            })?;

        Ok(Self::new(api_key))
    }

    /// Overrides the base URL, primarily for tests or proxies.
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into();
        self
    }

    /// Builds `TIME_SERIES_INTRADAY` for intraday equity OHLCV candles.
    ///
    /// Required: `symbol`, `interval`.
    /// Optional: `adjusted`, `extended_hours`, `month`, `outputsize`, `datatype`, `entitlement`.
    pub fn time_series_intraday(
        &self,
        symbol: impl Into<String>,
        interval: IntradayInterval,
        options: IntradayOptions,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params("TIME_SERIES_INTRADAY");
        push_param(&mut params, "symbol", symbol);
        push_param(&mut params, "interval", interval.as_str());
        options.push_into(&mut params);
        self.endpoint(params)
    }

    /// Builds `TIME_SERIES_DAILY` for raw daily equity OHLCV candles.
    ///
    /// Required: `symbol`.
    /// Optional: `outputsize`, `datatype`.
    pub fn time_series_daily(
        &self,
        symbol: impl Into<String>,
        options: TimeSeriesOptions,
    ) -> AlphaVantageEndpoint {
        self.symbol_time_series("TIME_SERIES_DAILY", symbol, options)
    }

    /// Builds `TIME_SERIES_DAILY_ADJUSTED` for split/dividend-adjusted daily equity candles.
    ///
    /// Required: `symbol`.
    /// Optional: `outputsize`, `datatype`.
    pub fn time_series_daily_adjusted(
        &self,
        symbol: impl Into<String>,
        options: TimeSeriesOptions,
    ) -> AlphaVantageEndpoint {
        self.symbol_time_series("TIME_SERIES_DAILY_ADJUSTED", symbol, options)
    }

    /// Builds `TIME_SERIES_WEEKLY` for raw weekly equity OHLCV candles.
    ///
    /// Required: `symbol`.
    /// Optional: `datatype`.
    pub fn time_series_weekly(
        &self,
        symbol: impl Into<String>,
        datatype: Option<DataType>,
    ) -> AlphaVantageEndpoint {
        self.symbol_datatype("TIME_SERIES_WEEKLY", symbol, datatype)
    }

    /// Builds `TIME_SERIES_WEEKLY_ADJUSTED` for adjusted weekly equity candles.
    ///
    /// Required: `symbol`.
    /// Optional: `datatype`.
    pub fn time_series_weekly_adjusted(
        &self,
        symbol: impl Into<String>,
        datatype: Option<DataType>,
    ) -> AlphaVantageEndpoint {
        self.symbol_datatype("TIME_SERIES_WEEKLY_ADJUSTED", symbol, datatype)
    }

    /// Builds `TIME_SERIES_MONTHLY` for raw monthly equity OHLCV candles.
    ///
    /// Required: `symbol`.
    /// Optional: `datatype`.
    pub fn time_series_monthly(
        &self,
        symbol: impl Into<String>,
        datatype: Option<DataType>,
    ) -> AlphaVantageEndpoint {
        self.symbol_datatype("TIME_SERIES_MONTHLY", symbol, datatype)
    }

    /// Builds `TIME_SERIES_MONTHLY_ADJUSTED` for adjusted monthly equity candles.
    ///
    /// Required: `symbol`.
    /// Optional: `datatype`.
    pub fn time_series_monthly_adjusted(
        &self,
        symbol: impl Into<String>,
        datatype: Option<DataType>,
    ) -> AlphaVantageEndpoint {
        self.symbol_datatype("TIME_SERIES_MONTHLY_ADJUSTED", symbol, datatype)
    }

    /// Builds `GLOBAL_QUOTE` for the latest price and volume snapshot of one symbol.
    ///
    /// Required: `symbol`.
    /// Optional: `datatype`, `entitlement`.
    pub fn global_quote(
        &self,
        symbol: impl Into<String>,
        options: QuoteOptions,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params("GLOBAL_QUOTE");
        push_param(&mut params, "symbol", symbol);
        options.push_into(&mut params);
        self.endpoint(params)
    }

    /// Builds `SYMBOL_SEARCH` to look up matching stock, ETF, or mutual fund symbols.
    ///
    /// Required: `keywords`.
    /// Optional: `datatype`.
    pub fn symbol_search(
        &self,
        keywords: impl Into<String>,
        datatype: Option<DataType>,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params("SYMBOL_SEARCH");
        push_param(&mut params, "keywords", keywords);
        push_optional(&mut params, "datatype", datatype);
        self.endpoint(params)
    }

    /// Builds `MARKET_STATUS` to check whether major global markets are open.
    ///
    /// Required: none beyond `apikey`.
    /// Optional: none.
    pub fn market_status(&self) -> AlphaVantageEndpoint {
        self.endpoint(base_params("MARKET_STATUS"))
    }

    /// Builds `INDEX_DATA` for daily, weekly, or monthly major index time series.
    ///
    /// Required: `symbol`, `interval`.
    /// Optional: `datatype`.
    pub fn index_data(
        &self,
        symbol: impl Into<String>,
        interval: IndexInterval,
        datatype: Option<DataType>,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params("INDEX_DATA");
        push_param(&mut params, "symbol", symbol);
        push_param(&mut params, "interval", interval.as_str());
        push_optional(&mut params, "datatype", datatype);
        self.endpoint(params)
    }

    /// Builds `INDEX_CATALOG` for the Alpha Vantage index catalog.
    ///
    /// Required: none beyond `apikey`.
    /// Optional: `datatype`.
    pub fn index_catalog(&self, datatype: Option<DataType>) -> AlphaVantageEndpoint {
        self.datatype_only("INDEX_CATALOG", datatype)
    }

    /// Builds `REALTIME_BULK_QUOTES` for realtime quotes across multiple symbols.
    ///
    /// Required: `symbols`.
    /// Optional: `datatype`, `entitlement`.
    pub fn realtime_bulk_quotes(
        &self,
        symbols: &[impl AsRef<str>],
        options: QuoteOptions,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params("REALTIME_BULK_QUOTES");
        push_param(&mut params, "symbol", join_csv(symbols));
        options.push_into(&mut params);
        self.endpoint(params)
    }

    /// Builds `REALTIME_OPTIONS` for the current US options chain or a single contract.
    ///
    /// Required: `symbol`.
    /// Optional: `require_greeks`, `contract`, `expiration`, `datatype`.
    pub fn realtime_options(
        &self,
        symbol: impl Into<String>,
        options: RealtimeOptions,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params("REALTIME_OPTIONS");
        push_param(&mut params, "symbol", symbol);
        options.push_into(&mut params);
        self.endpoint(params)
    }

    /// Builds `REALTIME_PUT_CALL_RATIO` for current options put/call ratios.
    ///
    /// Required: `symbol`.
    /// Optional: `expiration`.
    pub fn realtime_put_call_ratio(
        &self,
        symbol: impl Into<String>,
        expiration: Option<String>,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params("REALTIME_PUT_CALL_RATIO");
        push_param(&mut params, "symbol", symbol);
        push_optional(&mut params, "expiration", expiration);
        self.endpoint(params)
    }

    /// Builds `REALTIME_VOLUME_OPEN_INTEREST_RATIO` for current options volume/open-interest ratios.
    ///
    /// Required: `symbol`.
    /// Optional: `expiration`.
    pub fn realtime_volume_open_interest_ratio(
        &self,
        symbol: impl Into<String>,
        expiration: Option<String>,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params("REALTIME_VOLUME_OPEN_INTEREST_RATIO");
        push_param(&mut params, "symbol", symbol);
        push_optional(&mut params, "expiration", expiration);
        self.endpoint(params)
    }

    /// Builds `HISTORICAL_OPTIONS` for a historical US options chain or contract.
    ///
    /// Required: `symbol`.
    /// Optional: `date`, `contract`, `datatype`.
    pub fn historical_options(
        &self,
        symbol: impl Into<String>,
        options: HistoricalOptions,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params("HISTORICAL_OPTIONS");
        push_param(&mut params, "symbol", symbol);
        options.push_into(&mut params);
        self.endpoint(params)
    }

    /// Builds `HISTORICAL_PUT_CALL_RATIO` for historical options put/call ratios.
    ///
    /// Required: `symbol`.
    /// Optional: `date`.
    pub fn historical_put_call_ratio(
        &self,
        symbol: impl Into<String>,
        date: Option<String>,
    ) -> AlphaVantageEndpoint {
        self.symbol_date("HISTORICAL_PUT_CALL_RATIO", symbol, date)
    }

    /// Builds `HISTORICAL_VOLUME_OPEN_INTEREST_RATIO` for historical options volume/open-interest ratios.
    ///
    /// Required: `symbol`.
    /// Optional: `date`.
    pub fn historical_volume_open_interest_ratio(
        &self,
        symbol: impl Into<String>,
        date: Option<String>,
    ) -> AlphaVantageEndpoint {
        self.symbol_date("HISTORICAL_VOLUME_OPEN_INTEREST_RATIO", symbol, date)
    }

    /// Builds `NEWS_SENTIMENT` for market news and sentiment filtered by symbols, topics, and time.
    ///
    /// Required: none beyond `apikey`.
    /// Optional: `tickers`, `topics`, `time_from`, `time_to`, `sort`, `limit`.
    pub fn news_sentiment(&self, options: NewsSentimentOptions) -> AlphaVantageEndpoint {
        let mut params = base_params("NEWS_SENTIMENT");
        options.push_into(&mut params);
        self.endpoint(params)
    }

    /// Builds `EARNINGS_CALL_TRANSCRIPT` for one company's earnings call transcript.
    ///
    /// Required: `symbol`, `quarter`.
    /// Optional: none.
    pub fn earnings_call_transcript(
        &self,
        symbol: impl Into<String>,
        quarter: impl Into<String>,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params("EARNINGS_CALL_TRANSCRIPT");
        push_param(&mut params, "symbol", symbol);
        push_param(&mut params, "quarter", quarter);
        self.endpoint(params)
    }

    /// Builds `TOP_GAINERS_LOSERS` for the market's top gainers, losers, and most active symbols.
    ///
    /// Required: none beyond `apikey`.
    /// Optional: `entitlement`.
    pub fn top_gainers_losers(&self, entitlement: Option<Entitlement>) -> AlphaVantageEndpoint {
        let mut params = base_params("TOP_GAINERS_LOSERS");
        push_optional(&mut params, "entitlement", entitlement);
        self.endpoint(params)
    }

    /// Builds `INSIDER_TRANSACTIONS` for recent insider transaction activity.
    ///
    /// Required: none beyond `apikey`.
    /// Optional: `symbol`.
    pub fn insider_transactions(&self, symbol: Option<String>) -> AlphaVantageEndpoint {
        let mut params = base_params("INSIDER_TRANSACTIONS");
        push_optional(&mut params, "symbol", symbol);
        self.endpoint(params)
    }

    /// Builds `INSTITUTIONAL_HOLDINGS` for institutional ownership reported for a symbol.
    ///
    /// Required: `symbol`.
    /// Optional: none.
    pub fn institutional_holdings(&self, symbol: impl Into<String>) -> AlphaVantageEndpoint {
        self.symbol_only("INSTITUTIONAL_HOLDINGS", symbol)
    }

    /// Builds `ANALYTICS_FIXED_WINDOW` for fixed-window analytics over one or more symbols.
    ///
    /// Required: `symbols`, `range`.
    /// Optional: `interval`, `ohlc`, `calculations`.
    pub fn analytics_fixed_window(
        &self,
        symbols: &[impl AsRef<str>],
        range: impl Into<String>,
        options: AnalyticsOptions,
    ) -> AlphaVantageEndpoint {
        self.analytics("ANALYTICS_FIXED_WINDOW", symbols, range, options)
    }

    /// Builds `ANALYTICS_SLIDING_WINDOW` for rolling analytics over one or more symbols.
    ///
    /// Required: `symbols`, `range`.
    /// Optional: `interval`, `ohlc`, `window_size`, `calculations`.
    pub fn analytics_sliding_window(
        &self,
        symbols: &[impl AsRef<str>],
        range: impl Into<String>,
        options: AnalyticsOptions,
    ) -> AlphaVantageEndpoint {
        self.analytics("ANALYTICS_SLIDING_WINDOW", symbols, range, options)
    }

    /// Builds `OVERVIEW` for company profile, valuation, profitability, and other fundamentals.
    ///
    /// Required: `symbol`.
    /// Optional: none.
    pub fn company_overview(&self, symbol: impl Into<String>) -> AlphaVantageEndpoint {
        self.symbol_only("OVERVIEW", symbol)
    }

    /// Builds `ETF_PROFILE` for ETF metadata and holdings.
    ///
    /// Required: `symbol`.
    /// Optional: none.
    pub fn etf_profile(&self, symbol: impl Into<String>) -> AlphaVantageEndpoint {
        self.symbol_only("ETF_PROFILE", symbol)
    }

    /// Builds `DIVIDENDS` for historical dividend events.
    ///
    /// Required: `symbol`.
    /// Optional: `datatype`.
    pub fn dividends(
        &self,
        symbol: impl Into<String>,
        datatype: Option<DataType>,
    ) -> AlphaVantageEndpoint {
        self.symbol_datatype("DIVIDENDS", symbol, datatype)
    }

    /// Builds `SPLITS` for historical stock split events.
    ///
    /// Required: `symbol`.
    /// Optional: `datatype`.
    pub fn splits(
        &self,
        symbol: impl Into<String>,
        datatype: Option<DataType>,
    ) -> AlphaVantageEndpoint {
        self.symbol_datatype("SPLITS", symbol, datatype)
    }

    /// Builds `INCOME_STATEMENT` for annual and quarterly income statement data.
    ///
    /// Required: `symbol`.
    /// Optional: none.
    pub fn income_statement(&self, symbol: impl Into<String>) -> AlphaVantageEndpoint {
        self.symbol_only("INCOME_STATEMENT", symbol)
    }

    /// Builds `BALANCE_SHEET` for annual and quarterly balance sheet data.
    ///
    /// Required: `symbol`.
    /// Optional: none.
    pub fn balance_sheet(&self, symbol: impl Into<String>) -> AlphaVantageEndpoint {
        self.symbol_only("BALANCE_SHEET", symbol)
    }

    /// Builds `CASH_FLOW` for annual and quarterly cash flow data.
    ///
    /// Required: `symbol`.
    /// Optional: none.
    pub fn cash_flow(&self, symbol: impl Into<String>) -> AlphaVantageEndpoint {
        self.symbol_only("CASH_FLOW", symbol)
    }

    /// Builds `SHARES_OUTSTANDING` for current and historical shares outstanding.
    ///
    /// Required: `symbol`.
    /// Optional: `datatype`.
    pub fn shares_outstanding(
        &self,
        symbol: impl Into<String>,
        datatype: Option<DataType>,
    ) -> AlphaVantageEndpoint {
        self.symbol_datatype("SHARES_OUTSTANDING", symbol, datatype)
    }

    /// Builds `EARNINGS` for historical annual and quarterly earnings.
    ///
    /// Required: `symbol`.
    /// Optional: none.
    pub fn earnings(&self, symbol: impl Into<String>) -> AlphaVantageEndpoint {
        self.symbol_only("EARNINGS", symbol)
    }

    /// Builds `EARNINGS_ESTIMATES` for analyst earnings estimate data.
    ///
    /// Required: `symbol`.
    /// Optional: none.
    pub fn earnings_estimates(&self, symbol: impl Into<String>) -> AlphaVantageEndpoint {
        self.symbol_only("EARNINGS_ESTIMATES", symbol)
    }

    /// Builds `LISTING_STATUS` for active or delisted equities.
    ///
    /// Required: none beyond `apikey`.
    /// Optional: `date`, `state`.
    pub fn listing_status(&self, options: ListingStatusOptions) -> AlphaVantageEndpoint {
        let mut params = base_params("LISTING_STATUS");
        options.push_into(&mut params);
        self.endpoint(params)
    }

    /// Builds `EARNINGS_CALENDAR` for expected earnings report dates.
    ///
    /// Required: none beyond `apikey`.
    /// Optional: `symbol`, `horizon`.
    pub fn earnings_calendar(&self, options: CalendarOptions) -> AlphaVantageEndpoint {
        let mut params = base_params("EARNINGS_CALENDAR");
        options.push_into(&mut params);
        self.endpoint(params)
    }

    /// Builds `IPO_CALENDAR` for scheduled IPOs.
    ///
    /// Required: none beyond `apikey`.
    /// Optional: none.
    pub fn ipo_calendar(&self) -> AlphaVantageEndpoint {
        self.endpoint(base_params("IPO_CALENDAR"))
    }

    /// Builds `CURRENCY_EXCHANGE_RATE` for the realtime exchange rate between two currencies.
    ///
    /// Required: `from_currency`, `to_currency`.
    /// Optional: none.
    pub fn currency_exchange_rate(
        &self,
        from_currency: impl Into<String>,
        to_currency: impl Into<String>,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params("CURRENCY_EXCHANGE_RATE");
        push_param(&mut params, "from_currency", from_currency);
        push_param(&mut params, "to_currency", to_currency);
        self.endpoint(params)
    }

    /// Builds `FX_INTRADAY` for intraday forex exchange-rate candles.
    ///
    /// Required: `from_symbol`, `to_symbol`, `interval`.
    /// Optional: `outputsize`, `datatype`.
    pub fn fx_intraday(
        &self,
        from_symbol: impl Into<String>,
        to_symbol: impl Into<String>,
        interval: IntradayInterval,
        options: TimeSeriesOptions,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params("FX_INTRADAY");
        push_param(&mut params, "from_symbol", from_symbol);
        push_param(&mut params, "to_symbol", to_symbol);
        push_param(&mut params, "interval", interval.as_str());
        options.push_into(&mut params);
        self.endpoint(params)
    }

    /// Builds `FX_DAILY` for daily forex exchange-rate candles.
    ///
    /// Required: `from_symbol`, `to_symbol`.
    /// Optional: `outputsize`, `datatype`.
    pub fn fx_daily(
        &self,
        from_symbol: impl Into<String>,
        to_symbol: impl Into<String>,
        options: TimeSeriesOptions,
    ) -> AlphaVantageEndpoint {
        self.fx_time_series("FX_DAILY", from_symbol, to_symbol, options)
    }

    /// Builds `FX_WEEKLY` for weekly forex exchange-rate candles.
    ///
    /// Required: `from_symbol`, `to_symbol`.
    /// Optional: `datatype`.
    pub fn fx_weekly(
        &self,
        from_symbol: impl Into<String>,
        to_symbol: impl Into<String>,
        datatype: Option<DataType>,
    ) -> AlphaVantageEndpoint {
        self.fx_datatype("FX_WEEKLY", from_symbol, to_symbol, datatype)
    }

    /// Builds `FX_MONTHLY` for monthly forex exchange-rate candles.
    ///
    /// Required: `from_symbol`, `to_symbol`.
    /// Optional: `datatype`.
    pub fn fx_monthly(
        &self,
        from_symbol: impl Into<String>,
        to_symbol: impl Into<String>,
        datatype: Option<DataType>,
    ) -> AlphaVantageEndpoint {
        self.fx_datatype("FX_MONTHLY", from_symbol, to_symbol, datatype)
    }

    /// Builds `CRYPTO_INTRADAY` for intraday digital currency candles against a market currency.
    ///
    /// Required: `symbol`, `market`, `interval`.
    /// Optional: `outputsize`, `datatype`.
    pub fn crypto_intraday(
        &self,
        symbol: impl Into<String>,
        market: impl Into<String>,
        interval: IntradayInterval,
        options: TimeSeriesOptions,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params("CRYPTO_INTRADAY");
        push_param(&mut params, "symbol", symbol);
        push_param(&mut params, "market", market);
        push_param(&mut params, "interval", interval.as_str());
        options.push_into(&mut params);
        self.endpoint(params)
    }

    /// Builds `DIGITAL_CURRENCY_DAILY` for daily digital currency candles.
    ///
    /// Required: `symbol`, `market`.
    /// Optional: `datatype`.
    pub fn digital_currency_daily(
        &self,
        symbol: impl Into<String>,
        market: impl Into<String>,
        datatype: Option<DataType>,
    ) -> AlphaVantageEndpoint {
        self.crypto_datatype("DIGITAL_CURRENCY_DAILY", symbol, market, datatype)
    }

    /// Builds `DIGITAL_CURRENCY_WEEKLY` for weekly digital currency candles.
    ///
    /// Required: `symbol`, `market`.
    /// Optional: `datatype`.
    pub fn digital_currency_weekly(
        &self,
        symbol: impl Into<String>,
        market: impl Into<String>,
        datatype: Option<DataType>,
    ) -> AlphaVantageEndpoint {
        self.crypto_datatype("DIGITAL_CURRENCY_WEEKLY", symbol, market, datatype)
    }

    /// Builds `DIGITAL_CURRENCY_MONTHLY` for monthly digital currency candles.
    ///
    /// Required: `symbol`, `market`.
    /// Optional: `datatype`.
    pub fn digital_currency_monthly(
        &self,
        symbol: impl Into<String>,
        market: impl Into<String>,
        datatype: Option<DataType>,
    ) -> AlphaVantageEndpoint {
        self.crypto_datatype("DIGITAL_CURRENCY_MONTHLY", symbol, market, datatype)
    }

    /// Builds one commodity endpoint such as `WTI`, `BRENT`, `NATURAL_GAS`, or `COPPER`.
    ///
    /// Required: `commodity`.
    /// Optional: `interval`, `datatype`.
    pub fn commodity(
        &self,
        commodity: Commodity,
        options: CommodityOptions,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params(commodity.as_str());
        options.push_into(&mut params);
        self.endpoint(params)
    }

    /// Builds `REALTIME_BULK_QUOTES` for live gold or silver spot prices.
    ///
    /// Required: `symbol`.
    /// Optional: none.
    pub fn gold_silver_spot(&self, symbol: MetalSymbol) -> AlphaVantageEndpoint {
        let mut params = base_params("REALTIME_BULK_QUOTES");
        push_param(&mut params, "symbol", symbol.as_str());
        self.endpoint(params)
    }

    /// Builds `GOLD_SILVER_HISTORY` for daily, weekly, or monthly metal prices.
    ///
    /// Required: `symbol`, `interval`.
    /// Optional: none.
    pub fn gold_silver_history(
        &self,
        symbol: MetalSymbol,
        interval: CommodityInterval,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params("GOLD_SILVER_HISTORY");
        push_param(&mut params, "symbol", symbol.as_str());
        push_param(&mut params, "interval", interval.query_value());
        self.endpoint(params)
    }

    /// Builds `REAL_GDP` for US real GDP.
    ///
    /// Required: none beyond `apikey`.
    /// Optional: `interval`, `datatype`.
    pub fn real_gdp(&self, options: EconomicOptions) -> AlphaVantageEndpoint {
        self.economic("REAL_GDP", options)
    }

    /// Builds `REAL_GDP_PER_CAPITA` for US real GDP per capita.
    ///
    /// Required: none beyond `apikey`.
    /// Optional: `datatype`.
    pub fn real_gdp_per_capita(&self, datatype: Option<DataType>) -> AlphaVantageEndpoint {
        self.datatype_only("REAL_GDP_PER_CAPITA", datatype)
    }

    /// Builds `TREASURY_YIELD` for US treasury yields by maturity.
    ///
    /// Required: none beyond `apikey`.
    /// Optional: `interval`, `maturity`, `datatype`.
    pub fn treasury_yield(&self, options: TreasuryYieldOptions) -> AlphaVantageEndpoint {
        let mut params = base_params("TREASURY_YIELD");
        options.push_into(&mut params);
        self.endpoint(params)
    }

    /// Builds `FEDERAL_FUNDS_RATE` for the US federal funds rate.
    ///
    /// Required: none beyond `apikey`.
    /// Optional: `interval`, `datatype`.
    pub fn federal_funds_rate(&self, options: EconomicOptions) -> AlphaVantageEndpoint {
        self.economic("FEDERAL_FUNDS_RATE", options)
    }

    /// Builds `CPI` for US consumer price index data.
    ///
    /// Required: none beyond `apikey`.
    /// Optional: `interval`, `datatype`.
    pub fn cpi(&self, options: EconomicOptions) -> AlphaVantageEndpoint {
        self.economic("CPI", options)
    }

    /// Builds `INFLATION` for annual US inflation data.
    ///
    /// Required: none beyond `apikey`.
    /// Optional: `datatype`.
    pub fn inflation(&self, datatype: Option<DataType>) -> AlphaVantageEndpoint {
        self.datatype_only("INFLATION", datatype)
    }

    /// Builds `RETAIL_SALES` for US advance retail sales data.
    ///
    /// Required: none beyond `apikey`.
    /// Optional: `datatype`.
    pub fn retail_sales(&self, datatype: Option<DataType>) -> AlphaVantageEndpoint {
        self.datatype_only("RETAIL_SALES", datatype)
    }

    /// Builds `DURABLES` for US durable goods orders.
    ///
    /// Required: none beyond `apikey`.
    /// Optional: `datatype`.
    pub fn durable_goods_orders(&self, datatype: Option<DataType>) -> AlphaVantageEndpoint {
        self.datatype_only("DURABLES", datatype)
    }

    /// Builds `UNEMPLOYMENT` for the US unemployment rate.
    ///
    /// Required: none beyond `apikey`.
    /// Optional: `datatype`.
    pub fn unemployment_rate(&self, datatype: Option<DataType>) -> AlphaVantageEndpoint {
        self.datatype_only("UNEMPLOYMENT", datatype)
    }

    /// Builds `NONFARM_PAYROLL` for US nonfarm payroll data.
    ///
    /// Required: none beyond `apikey`.
    /// Optional: `datatype`.
    pub fn nonfarm_payroll(&self, datatype: Option<DataType>) -> AlphaVantageEndpoint {
        self.datatype_only("NONFARM_PAYROLL", datatype)
    }

    /// Builds a technical indicator endpoint such as `SMA`, `EMA`, `RSI`, `MACD`, or `BBANDS`.
    ///
    /// Required: varies by indicator, commonly `symbol`, `interval`, `time_period`, and `series_type`.
    /// Optional: `month`, `datatype`, and indicator-specific parameters in `extra_params`.
    pub fn technical_indicator(
        &self,
        indicator: TechnicalIndicator,
        options: TechnicalIndicatorOptions,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params(indicator.as_str());
        options.push_into(&mut params);
        self.endpoint(params)
    }

    fn endpoint(&self, mut params: Vec<(String, String)>) -> AlphaVantageEndpoint {
        push_param(&mut params, "apikey", self.api_key.clone());
        AlphaVantageEndpoint::new(self.base_url.clone(), params)
    }

    fn symbol_only(
        &self,
        function: &'static str,
        symbol: impl Into<String>,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params(function);
        push_param(&mut params, "symbol", symbol);
        self.endpoint(params)
    }

    fn symbol_datatype(
        &self,
        function: &'static str,
        symbol: impl Into<String>,
        datatype: Option<DataType>,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params(function);
        push_param(&mut params, "symbol", symbol);
        push_optional(&mut params, "datatype", datatype);
        self.endpoint(params)
    }

    fn symbol_time_series(
        &self,
        function: &'static str,
        symbol: impl Into<String>,
        options: TimeSeriesOptions,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params(function);
        push_param(&mut params, "symbol", symbol);
        options.push_into(&mut params);
        self.endpoint(params)
    }

    fn symbol_date(
        &self,
        function: &'static str,
        symbol: impl Into<String>,
        date: Option<String>,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params(function);
        push_param(&mut params, "symbol", symbol);
        push_optional(&mut params, "date", date);
        self.endpoint(params)
    }

    fn analytics(
        &self,
        function: &'static str,
        symbols: &[impl AsRef<str>],
        range: impl Into<String>,
        options: AnalyticsOptions,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params(function);
        push_param(&mut params, "symbols", join_csv(symbols));
        push_param(&mut params, "range", range);
        options.push_into(&mut params);
        self.endpoint(params)
    }

    fn fx_time_series(
        &self,
        function: &'static str,
        from_symbol: impl Into<String>,
        to_symbol: impl Into<String>,
        options: TimeSeriesOptions,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params(function);
        push_param(&mut params, "from_symbol", from_symbol);
        push_param(&mut params, "to_symbol", to_symbol);
        options.push_into(&mut params);
        self.endpoint(params)
    }

    fn fx_datatype(
        &self,
        function: &'static str,
        from_symbol: impl Into<String>,
        to_symbol: impl Into<String>,
        datatype: Option<DataType>,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params(function);
        push_param(&mut params, "from_symbol", from_symbol);
        push_param(&mut params, "to_symbol", to_symbol);
        push_optional(&mut params, "datatype", datatype);
        self.endpoint(params)
    }

    fn crypto_datatype(
        &self,
        function: &'static str,
        symbol: impl Into<String>,
        market: impl Into<String>,
        datatype: Option<DataType>,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params(function);
        push_param(&mut params, "symbol", symbol);
        push_param(&mut params, "market", market);
        push_optional(&mut params, "datatype", datatype);
        self.endpoint(params)
    }

    fn economic(&self, function: &'static str, options: EconomicOptions) -> AlphaVantageEndpoint {
        let mut params = base_params(function);
        options.push_into(&mut params);
        self.endpoint(params)
    }

    fn datatype_only(
        &self,
        function: &'static str,
        datatype: Option<DataType>,
    ) -> AlphaVantageEndpoint {
        let mut params = base_params(function);
        push_optional(&mut params, "datatype", datatype);
        self.endpoint(params)
    }
}

/// Live Alpha Vantage market data source backed by equity CSV time series requests.
///
/// Based on the current Alpha Vantage documentation:
/// - `TIME_SERIES_INTRADAY` supports `1min`, `5min`, `15min`, `30min`, and `60min`
/// - `TIME_SERIES_DAILY` supports `outputsize=compact` for the latest 100 data points
/// - `TIME_SERIES_WEEKLY` and `TIME_SERIES_MONTHLY` return full history
#[derive(Debug, Clone)]
pub struct AlphaVantageLiveDataSource {
    client: AlphaVantageClient,
    http: HttpClient,
    rate_limiter: Arc<Mutex<AlphaVantageRateLimiter>>,
}

impl AlphaVantageLiveDataSource {
    /// Creates a live data source from an explicit Alpha Vantage client.
    pub fn new(client: AlphaVantageClient) -> Self {
        Self {
            client,
            http: HttpClient::new(),
            rate_limiter: Arc::new(Mutex::new(AlphaVantageRateLimiter::new(
                DEFAULT_CALLS_PER_MINUTE,
                DEFAULT_CALLS_PER_SECOND,
            ))),
        }
    }

    /// Creates a live data source from `ALPHAVANTAGE_API_KEY` or `ALPHA_VANTAGE_API_KEY`.
    pub fn from_env() -> Result<Self, AlphaVantageError> {
        let calls_per_minute = parse_rate_limit_value(
            env::var(CALLS_PER_MINUTE_ENV).ok().as_deref(),
            DEFAULT_CALLS_PER_MINUTE,
        );
        let calls_per_second = parse_rate_limit_value(
            env::var(CALLS_PER_SECOND_ENV).ok().as_deref(),
            DEFAULT_CALLS_PER_SECOND,
        );

        Ok(Self::new(AlphaVantageClient::from_env()?)
            .with_rate_limits(calls_per_minute, calls_per_second))
    }

    /// Overrides the live request rate limits.
    pub fn with_rate_limits(mut self, calls_per_minute: usize, calls_per_second: usize) -> Self {
        self.rate_limiter = Arc::new(Mutex::new(AlphaVantageRateLimiter::new(
            calls_per_minute,
            calls_per_second,
        )));
        self
    }

    fn fetch_intraday_series(
        &self,
        asset: &Asset,
        interval: IntradayInterval,
        timeframe: TimeFrame,
        lookback: usize,
    ) -> Result<PriceSeries, MarketDataError> {
        let output_size = if lookback > 100 {
            OutputSize::Full
        } else {
            OutputSize::Compact
        };
        let endpoint = self.client.time_series_intraday(
            asset.symbol(),
            interval,
            IntradayOptions {
                extended_hours: Some(false),
                output_size: Some(output_size),
                datatype: Some(DataType::Csv),
                ..Default::default()
            },
        );

        let body = self.fetch_csv(endpoint)?;
        let bars = parse_intraday_csv(asset, &body)?;
        self.build_series(asset, timeframe, bars, lookback)
    }

    fn fetch_daily_series(
        &self,
        asset: &Asset,
        lookback: usize,
    ) -> Result<PriceSeries, MarketDataError> {
        let endpoint = self.client.time_series_daily(
            asset.symbol(),
            TimeSeriesOptions {
                output_size: Some(OutputSize::Compact),
                datatype: Some(DataType::Csv),
            },
        );

        let body = self.fetch_csv(endpoint)?;
        let bars = parse_daily_csv(asset, &body)?;
        self.build_series(asset, TimeFrame::Daily, bars, lookback)
    }

    fn fetch_weekly_series(
        &self,
        asset: &Asset,
        lookback: usize,
    ) -> Result<PriceSeries, MarketDataError> {
        let endpoint = self
            .client
            .time_series_weekly(asset.symbol(), Some(DataType::Csv));
        let body = self.fetch_csv(endpoint)?;
        let bars = parse_daily_csv(asset, &body)?;
        self.build_series(asset, TimeFrame::Weekly, bars, lookback)
    }

    fn fetch_monthly_series(
        &self,
        asset: &Asset,
        lookback: usize,
    ) -> Result<PriceSeries, MarketDataError> {
        let endpoint = self
            .client
            .time_series_monthly(asset.symbol(), Some(DataType::Csv));
        let body = self.fetch_csv(endpoint)?;
        let bars = parse_daily_csv(asset, &body)?;
        self.build_series(asset, TimeFrame::Monthly, bars, lookback)
    }

    fn fetch_csv(&self, endpoint: AlphaVantageEndpoint) -> Result<String, MarketDataError> {
        self.acquire_rate_limit()?;
        let url = endpoint.url();
        let body = self
            .http
            .get(&url)
            .send()
            .and_then(|response| response.error_for_status())
            .map_err(|error| MarketDataError::Source(error.to_string()))?
            .text()
            .map_err(|error| MarketDataError::Source(error.to_string()))?;

        if live_debug_enabled() {
            eprintln!("[alphavantage debug] url={}", redact_apikey_from_url(&url));
            eprintln!(
                "[alphavantage debug] response-preview={}",
                response_preview(&body, 600)
            );
        }

        Ok(body)
    }

    fn acquire_rate_limit(&self) -> Result<(), MarketDataError> {
        loop {
            let wait_duration = {
                let mut limiter = self.rate_limiter.lock().map_err(|error| {
                    MarketDataError::Source(format!(
                        "failed to lock Alpha Vantage rate limiter: {error}"
                    ))
                })?;
                limiter.acquire_or_wait(Instant::now())
            };

            match wait_duration {
                Some(duration) => thread::sleep(duration),
                None => return Ok(()),
            }
        }
    }

    fn build_series(
        &self,
        asset: &Asset,
        timeframe: TimeFrame,
        bars: Vec<Bar>,
        lookback: usize,
    ) -> Result<PriceSeries, MarketDataError> {
        let needed = lookback.max(1);
        if bars.is_empty() {
            return Err(MarketDataError::Source(format!(
                "Alpha Vantage returned no bars for {}",
                asset.symbol()
            )));
        }

        let trimmed = if bars.len() > needed {
            bars[bars.len() - needed..].to_vec()
        } else {
            bars
        };

        Ok(PriceSeries::new(asset.clone(), timeframe, trimmed))
    }
}

impl MarketDataSource for AlphaVantageLiveDataSource {
    fn load_price_history(
        &self,
        asset: &Asset,
        timeframe: TimeFrame,
        lookback: usize,
    ) -> Result<PriceSeries, MarketDataError> {
        match timeframe {
            TimeFrame::Minutes(1) => {
                self.fetch_intraday_series(asset, IntradayInterval::OneMinute, timeframe, lookback)
            }
            TimeFrame::Minutes(5) => self.fetch_intraday_series(
                asset,
                IntradayInterval::FiveMinutes,
                timeframe,
                lookback,
            ),
            TimeFrame::Minutes(15) => self.fetch_intraday_series(
                asset,
                IntradayInterval::FifteenMinutes,
                timeframe,
                lookback,
            ),
            TimeFrame::Minutes(30) => self.fetch_intraday_series(
                asset,
                IntradayInterval::ThirtyMinutes,
                timeframe,
                lookback,
            ),
            TimeFrame::Minutes(60) | TimeFrame::Hourly => self.fetch_intraday_series(
                asset,
                IntradayInterval::SixtyMinutes,
                timeframe,
                lookback,
            ),
            TimeFrame::Daily => self.fetch_daily_series(asset, lookback),
            TimeFrame::Weekly => self.fetch_weekly_series(asset, lookback),
            TimeFrame::Monthly => self.fetch_monthly_series(asset, lookback),
            unsupported => Err(MarketDataError::Source(format!(
                "AlphaVantageLiveDataSource does not support the requested timeframe {unsupported:?}"
            ))),
        }
    }
}

#[derive(Debug)]
struct AlphaVantageRateLimiter {
    calls_per_minute: usize,
    calls_per_second: usize,
    minute_window: VecDeque<Instant>,
    second_window: VecDeque<Instant>,
}

impl AlphaVantageRateLimiter {
    fn new(calls_per_minute: usize, calls_per_second: usize) -> Self {
        Self {
            calls_per_minute: calls_per_minute.max(1),
            calls_per_second: calls_per_second.max(1),
            minute_window: VecDeque::new(),
            second_window: VecDeque::new(),
        }
    }

    fn acquire_or_wait(&mut self, now: Instant) -> Option<Duration> {
        self.prune(now);

        let minute_wait = if self.minute_window.len() >= self.calls_per_minute {
            self.minute_window
                .front()
                .map(|instant| now.duration_since(*instant))
                .map(|elapsed| Duration::from_secs(60).saturating_sub(elapsed))
                .filter(|duration| !duration.is_zero())
        } else {
            None
        };

        let second_wait = if self.second_window.len() >= self.calls_per_second {
            self.second_window
                .front()
                .map(|instant| now.duration_since(*instant))
                .map(|elapsed| Duration::from_secs(1).saturating_sub(elapsed))
                .filter(|duration| !duration.is_zero())
        } else {
            None
        };

        match (minute_wait, second_wait) {
            (None, None) => {
                self.minute_window.push_back(now);
                self.second_window.push_back(now);
                None
            }
            (Some(wait), None) | (None, Some(wait)) => Some(wait),
            (Some(minute_wait), Some(second_wait)) => Some(minute_wait.max(second_wait)),
        }
    }

    fn prune(&mut self, now: Instant) {
        while self
            .minute_window
            .front()
            .is_some_and(|instant| now.duration_since(*instant) >= Duration::from_secs(60))
        {
            self.minute_window.pop_front();
        }

        while self
            .second_window
            .front()
            .is_some_and(|instant| now.duration_since(*instant) >= Duration::from_secs(1))
        {
            self.second_window.pop_front();
        }
    }
}

/// Intraday intervals accepted by stock, FX, and crypto intraday endpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntradayInterval {
    OneMinute,
    FiveMinutes,
    FifteenMinutes,
    ThirtyMinutes,
    SixtyMinutes,
}

impl IntradayInterval {
    fn as_str(self) -> &'static str {
        match self {
            Self::OneMinute => "1min",
            Self::FiveMinutes => "5min",
            Self::FifteenMinutes => "15min",
            Self::ThirtyMinutes => "30min",
            Self::SixtyMinutes => "60min",
        }
    }
}

/// Index data intervals supported by `INDEX_DATA`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexInterval {
    Daily,
    Weekly,
    Monthly,
}

impl IndexInterval {
    fn as_str(self) -> &'static str {
        match self {
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Monthly => "monthly",
        }
    }
}

/// Response sizes supported by endpoints with an `outputsize` parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputSize {
    Compact,
    Full,
}

impl QueryValue for OutputSize {
    fn query_value(self) -> String {
        match self {
            Self::Compact => "compact",
            Self::Full => "full",
        }
        .to_string()
    }
}

/// Response formats supported by endpoints with a `datatype` parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataType {
    Json,
    Csv,
}

impl QueryValue for DataType {
    fn query_value(self) -> String {
        match self {
            Self::Json => "json",
            Self::Csv => "csv",
        }
        .to_string()
    }
}

/// Market-data freshness requested from endpoints with an `entitlement` parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entitlement {
    Realtime,
    Delayed,
}

impl QueryValue for Entitlement {
    fn query_value(self) -> String {
        match self {
            Self::Realtime => "realtime",
            Self::Delayed => "delayed",
        }
        .to_string()
    }
}

/// Sort modes supported by `NEWS_SENTIMENT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewsSort {
    Latest,
    Earliest,
    Relevance,
}

impl QueryValue for NewsSort {
    fn query_value(self) -> String {
        match self {
            Self::Latest => "LATEST",
            Self::Earliest => "EARLIEST",
            Self::Relevance => "RELEVANCE",
        }
        .to_string()
    }
}

/// Listing states supported by `LISTING_STATUS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListingState {
    Active,
    Delisted,
}

impl QueryValue for ListingState {
    fn query_value(self) -> String {
        match self {
            Self::Active => "active",
            Self::Delisted => "delisted",
        }
        .to_string()
    }
}

/// Earnings calendar horizons supported by `EARNINGS_CALENDAR`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarHorizon {
    ThreeMonths,
    SixMonths,
    TwelveMonths,
}

impl QueryValue for CalendarHorizon {
    fn query_value(self) -> String {
        match self {
            Self::ThreeMonths => "3month",
            Self::SixMonths => "6month",
            Self::TwelveMonths => "12month",
        }
        .to_string()
    }
}

/// Commodity functions supported by the generic commodity endpoint builder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Commodity {
    Wti,
    Brent,
    NaturalGas,
    Copper,
    Aluminum,
    Wheat,
    Corn,
    Cotton,
    Sugar,
    Coffee,
    AllCommodities,
}

impl Commodity {
    fn as_str(self) -> &'static str {
        match self {
            Self::Wti => "WTI",
            Self::Brent => "BRENT",
            Self::NaturalGas => "NATURAL_GAS",
            Self::Copper => "COPPER",
            Self::Aluminum => "ALUMINUM",
            Self::Wheat => "WHEAT",
            Self::Corn => "CORN",
            Self::Cotton => "COTTON",
            Self::Sugar => "SUGAR",
            Self::Coffee => "COFFEE",
            Self::AllCommodities => "ALL_COMMODITIES",
        }
    }
}

/// Gold and silver symbols accepted by Alpha Vantage metal endpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetalSymbol {
    Gold,
    Xau,
    Silver,
    Xag,
}

impl MetalSymbol {
    fn as_str(self) -> &'static str {
        match self {
            Self::Gold => "GOLD",
            Self::Xau => "XAU",
            Self::Silver => "SILVER",
            Self::Xag => "XAG",
        }
    }
}

/// Commodity and metal-history intervals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommodityInterval {
    Daily,
    Weekly,
    Monthly,
}

impl QueryValue for CommodityInterval {
    fn query_value(self) -> String {
        match self {
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Monthly => "monthly",
        }
        .to_string()
    }
}

/// Economic indicator intervals; each endpoint supports the subset documented by Alpha Vantage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EconomicInterval {
    Daily,
    Weekly,
    Monthly,
    Quarterly,
    Annual,
}

impl QueryValue for EconomicInterval {
    fn query_value(self) -> String {
        match self {
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Monthly => "monthly",
            Self::Quarterly => "quarterly",
            Self::Annual => "annual",
        }
        .to_string()
    }
}

/// Treasury maturities supported by `TREASURY_YIELD`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreasuryMaturity {
    ThreeMonth,
    TwoYear,
    FiveYear,
    SevenYear,
    TenYear,
    ThirtyYear,
}

impl QueryValue for TreasuryMaturity {
    fn query_value(self) -> String {
        match self {
            Self::ThreeMonth => "3month",
            Self::TwoYear => "2year",
            Self::FiveYear => "5year",
            Self::SevenYear => "7year",
            Self::TenYear => "10year",
            Self::ThirtyYear => "30year",
        }
        .to_string()
    }
}

/// Technical indicator functions supported by `technical_indicator`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TechnicalIndicator {
    Sma,
    Ema,
    Wma,
    Dema,
    Tema,
    Trima,
    Kama,
    Mama,
    Vwap,
    T3,
    Macd,
    MacdExt,
    Stoch,
    StochF,
    Rsi,
    StochRsi,
    WillR,
    Adx,
    Adxr,
    Apo,
    Ppo,
    Mom,
    Bop,
    Cci,
    Cmo,
    Roc,
    Rocr,
    Aroon,
    AroonOsc,
    Mfi,
    Trix,
    UltOsc,
    Dx,
    MinusDi,
    PlusDi,
    MinusDm,
    PlusDm,
    Bbands,
    Midpoint,
    Midprice,
    Sar,
    Trange,
    Atr,
    Natr,
    Ad,
    Adosc,
    Obv,
    HtTrendline,
    HtSine,
    HtTrendmode,
    HtDcperiod,
    HtDcphase,
    HtPhasor,
}

impl TechnicalIndicator {
    fn as_str(self) -> &'static str {
        match self {
            Self::Sma => "SMA",
            Self::Ema => "EMA",
            Self::Wma => "WMA",
            Self::Dema => "DEMA",
            Self::Tema => "TEMA",
            Self::Trima => "TRIMA",
            Self::Kama => "KAMA",
            Self::Mama => "MAMA",
            Self::Vwap => "VWAP",
            Self::T3 => "T3",
            Self::Macd => "MACD",
            Self::MacdExt => "MACDEXT",
            Self::Stoch => "STOCH",
            Self::StochF => "STOCHF",
            Self::Rsi => "RSI",
            Self::StochRsi => "STOCHRSI",
            Self::WillR => "WILLR",
            Self::Adx => "ADX",
            Self::Adxr => "ADXR",
            Self::Apo => "APO",
            Self::Ppo => "PPO",
            Self::Mom => "MOM",
            Self::Bop => "BOP",
            Self::Cci => "CCI",
            Self::Cmo => "CMO",
            Self::Roc => "ROC",
            Self::Rocr => "ROCR",
            Self::Aroon => "AROON",
            Self::AroonOsc => "AROONOSC",
            Self::Mfi => "MFI",
            Self::Trix => "TRIX",
            Self::UltOsc => "ULTOSC",
            Self::Dx => "DX",
            Self::MinusDi => "MINUS_DI",
            Self::PlusDi => "PLUS_DI",
            Self::MinusDm => "MINUS_DM",
            Self::PlusDm => "PLUS_DM",
            Self::Bbands => "BBANDS",
            Self::Midpoint => "MIDPOINT",
            Self::Midprice => "MIDPRICE",
            Self::Sar => "SAR",
            Self::Trange => "TRANGE",
            Self::Atr => "ATR",
            Self::Natr => "NATR",
            Self::Ad => "AD",
            Self::Adosc => "ADOSC",
            Self::Obv => "OBV",
            Self::HtTrendline => "HT_TRENDLINE",
            Self::HtSine => "HT_SINE",
            Self::HtTrendmode => "HT_TRENDMODE",
            Self::HtDcperiod => "HT_DCPERIOD",
            Self::HtDcphase => "HT_DCPHASE",
            Self::HtPhasor => "HT_PHASOR",
        }
    }
}

/// Technical indicator intervals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TechnicalInterval {
    OneMinute,
    FiveMinutes,
    FifteenMinutes,
    ThirtyMinutes,
    SixtyMinutes,
    Daily,
    Weekly,
    Monthly,
}

impl QueryValue for TechnicalInterval {
    fn query_value(self) -> String {
        match self {
            Self::OneMinute => "1min",
            Self::FiveMinutes => "5min",
            Self::FifteenMinutes => "15min",
            Self::ThirtyMinutes => "30min",
            Self::SixtyMinutes => "60min",
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Monthly => "monthly",
        }
        .to_string()
    }
}

/// Price series choices supported by technical indicators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeriesType {
    Open,
    High,
    Low,
    Close,
}

impl QueryValue for SeriesType {
    fn query_value(self) -> String {
        match self {
            Self::Open => "open",
            Self::High => "high",
            Self::Low => "low",
            Self::Close => "close",
        }
        .to_string()
    }
}

/// Optional parameters for `TIME_SERIES_INTRADAY`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IntradayOptions {
    /// Optional: set raw versus split/dividend-adjusted prices.
    pub adjusted: Option<bool>,
    /// Optional: include or exclude pre-market and post-market candles.
    pub extended_hours: Option<bool>,
    /// Optional: request a historical month in `YYYY-MM` format.
    pub month: Option<String>,
    /// Optional: request compact or full output.
    pub output_size: Option<OutputSize>,
    /// Optional: request JSON or CSV output.
    pub datatype: Option<DataType>,
    /// Optional: request realtime or delayed freshness when entitled.
    pub entitlement: Option<Entitlement>,
}

impl IntradayOptions {
    fn push_into(self, params: &mut Vec<(String, String)>) {
        push_optional_bool(params, "adjusted", self.adjusted);
        push_optional_bool(params, "extended_hours", self.extended_hours);
        push_optional(params, "month", self.month);
        push_optional(params, "outputsize", self.output_size);
        push_optional(params, "datatype", self.datatype);
        push_optional(params, "entitlement", self.entitlement);
    }
}

/// Optional `outputsize` and `datatype` parameters for time-series endpoints.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TimeSeriesOptions {
    /// Optional: request compact or full output.
    pub output_size: Option<OutputSize>,
    /// Optional: request JSON or CSV output.
    pub datatype: Option<DataType>,
}

impl TimeSeriesOptions {
    fn push_into(self, params: &mut Vec<(String, String)>) {
        push_optional(params, "outputsize", self.output_size);
        push_optional(params, "datatype", self.datatype);
    }
}

/// Optional quote parameters for quote endpoints.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuoteOptions {
    /// Optional: request JSON or CSV output.
    pub datatype: Option<DataType>,
    /// Optional: request realtime or delayed freshness when entitled.
    pub entitlement: Option<Entitlement>,
}

impl QuoteOptions {
    fn push_into(self, params: &mut Vec<(String, String)>) {
        push_optional(params, "datatype", self.datatype);
        push_optional(params, "entitlement", self.entitlement);
    }
}

/// Optional parameters for `REALTIME_OPTIONS`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RealtimeOptions {
    /// Optional: restrict the response to one options contract ID.
    pub contract: Option<String>,
    /// Optional: restrict the response to an expiration date in `YYYY-MM-DD` format.
    pub expiration: Option<String>,
    /// Optional: include greeks and implied volatility fields.
    pub require_greeks: Option<bool>,
    /// Optional: request JSON or CSV output.
    pub datatype: Option<DataType>,
}

impl RealtimeOptions {
    fn push_into(self, params: &mut Vec<(String, String)>) {
        push_optional_bool(params, "require_greeks", self.require_greeks);
        push_optional(params, "contract", self.contract);
        push_optional(params, "expiration", self.expiration);
        push_optional(params, "datatype", self.datatype);
    }
}

/// Optional parameters for `HISTORICAL_OPTIONS`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoricalOptions {
    /// Optional: request one trading date in `YYYY-MM-DD` format.
    pub date: Option<String>,
    /// Optional: restrict the response to one options contract ID.
    pub contract: Option<String>,
    /// Optional: request JSON or CSV output.
    pub datatype: Option<DataType>,
}

impl HistoricalOptions {
    fn push_into(self, params: &mut Vec<(String, String)>) {
        push_optional(params, "date", self.date);
        push_optional(params, "contract", self.contract);
        push_optional(params, "datatype", self.datatype);
    }
}

/// Optional filters for `NEWS_SENTIMENT`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewsSentimentOptions {
    /// Optional: stock, crypto, or forex symbols to filter by.
    pub tickers: Vec<String>,
    /// Optional: supported news topics to filter by.
    pub topics: Vec<String>,
    /// Optional: start timestamp in `YYYYMMDDTHHMM` format.
    pub time_from: Option<String>,
    /// Optional: end timestamp in `YYYYMMDDTHHMM` format.
    pub time_to: Option<String>,
    /// Optional: response sort order.
    pub sort: Option<NewsSort>,
    /// Optional: maximum number of articles to return.
    pub limit: Option<u16>,
}

impl NewsSentimentOptions {
    fn push_into(self, params: &mut Vec<(String, String)>) {
        push_optional_nonempty(params, "tickers", self.tickers);
        push_optional_nonempty(params, "topics", self.topics);
        push_optional(params, "time_from", self.time_from);
        push_optional(params, "time_to", self.time_to);
        push_optional(params, "sort", self.sort);
        push_optional(params, "limit", self.limit.map(|limit| limit.to_string()));
    }
}

/// Optional parameters for analytics endpoints.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnalyticsOptions {
    /// Optional: sampling interval.
    pub interval: Option<TechnicalInterval>,
    /// Optional: OHLC field selection accepted by the analytics endpoint.
    pub ohlc: Option<String>,
    /// Optional: rolling window size for `ANALYTICS_SLIDING_WINDOW`.
    pub window_size: Option<u16>,
    /// Optional: calculation names to include.
    pub calculations: Vec<String>,
}

impl AnalyticsOptions {
    fn push_into(self, params: &mut Vec<(String, String)>) {
        push_optional(params, "interval", self.interval);
        push_optional(params, "ohlc", self.ohlc);
        push_optional(
            params,
            "window_size",
            self.window_size.map(|size| size.to_string()),
        );
        push_optional_nonempty(params, "calculations", self.calculations);
    }
}

/// Optional parameters for `LISTING_STATUS`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListingStatusOptions {
    /// Optional: listing snapshot date in `YYYY-MM-DD` format.
    pub date: Option<String>,
    /// Optional: active or delisted symbols.
    pub state: Option<ListingState>,
}

impl ListingStatusOptions {
    fn push_into(self, params: &mut Vec<(String, String)>) {
        push_optional(params, "date", self.date);
        push_optional(params, "state", self.state);
    }
}

/// Optional parameters for `EARNINGS_CALENDAR`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CalendarOptions {
    /// Optional: restrict the calendar to one symbol.
    pub symbol: Option<String>,
    /// Optional: calendar horizon.
    pub horizon: Option<CalendarHorizon>,
}

impl CalendarOptions {
    fn push_into(self, params: &mut Vec<(String, String)>) {
        push_optional(params, "symbol", self.symbol);
        push_optional(params, "horizon", self.horizon);
    }
}

/// Optional parameters for commodity endpoints.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommodityOptions {
    /// Optional: daily, weekly, or monthly frequency.
    pub interval: Option<CommodityInterval>,
    /// Optional: request JSON or CSV output.
    pub datatype: Option<DataType>,
}

impl CommodityOptions {
    fn push_into(self, params: &mut Vec<(String, String)>) {
        push_optional(params, "interval", self.interval);
        push_optional(params, "datatype", self.datatype);
    }
}

/// Optional parameters for economic indicator endpoints.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EconomicOptions {
    /// Optional: frequency supported by the selected indicator.
    pub interval: Option<EconomicInterval>,
    /// Optional: request JSON or CSV output.
    pub datatype: Option<DataType>,
}

impl EconomicOptions {
    fn push_into(self, params: &mut Vec<(String, String)>) {
        push_optional(params, "interval", self.interval);
        push_optional(params, "datatype", self.datatype);
    }
}

/// Optional parameters for `TREASURY_YIELD`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TreasuryYieldOptions {
    /// Optional: daily, weekly, or monthly frequency.
    pub interval: Option<EconomicInterval>,
    /// Optional: treasury maturity.
    pub maturity: Option<TreasuryMaturity>,
    /// Optional: request JSON or CSV output.
    pub datatype: Option<DataType>,
}

impl TreasuryYieldOptions {
    fn push_into(self, params: &mut Vec<(String, String)>) {
        push_optional(params, "interval", self.interval);
        push_optional(params, "maturity", self.maturity);
        push_optional(params, "datatype", self.datatype);
    }
}

/// Parameters for technical indicators, including indicator-specific extras.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TechnicalIndicatorOptions {
    /// Required by most indicators: equity, FX pair, or crypto pair symbol.
    pub symbol: Option<String>,
    /// Required by most indicators: sampling interval.
    pub interval: Option<TechnicalInterval>,
    /// Required by many indicators: lookback period.
    pub time_period: Option<u16>,
    /// Required by many indicators: price field to analyze.
    pub series_type: Option<SeriesType>,
    /// Optional: historical intraday month in `YYYY-MM` format.
    pub month: Option<String>,
    /// Optional: request JSON or CSV output.
    pub datatype: Option<DataType>,
    /// Optional or required indicator-specific parameters such as `fastperiod` or `matype`.
    pub extra_params: Vec<(String, String)>,
}

impl TechnicalIndicatorOptions {
    fn push_into(self, params: &mut Vec<(String, String)>) {
        push_optional(params, "symbol", self.symbol);
        push_optional(params, "interval", self.interval);
        push_optional(
            params,
            "time_period",
            self.time_period.map(|period| period.to_string()),
        );
        push_optional(params, "series_type", self.series_type);
        push_optional(params, "month", self.month);
        push_optional(params, "datatype", self.datatype);
        params.extend(self.extra_params);
    }
}

trait QueryValue {
    fn query_value(self) -> String;
}

impl QueryValue for String {
    fn query_value(self) -> String {
        self
    }
}

impl QueryValue for &str {
    fn query_value(self) -> String {
        self.to_string()
    }
}

fn base_params(function: &'static str) -> Vec<(String, String)> {
    vec![("function".to_string(), function.to_string())]
}

fn push_param(params: &mut Vec<(String, String)>, key: &'static str, value: impl Into<String>) {
    params.push((key.to_string(), value.into()));
}

fn push_optional<T: QueryValue>(
    params: &mut Vec<(String, String)>,
    key: &'static str,
    value: Option<T>,
) {
    if let Some(value) = value {
        params.push((key.to_string(), value.query_value()));
    }
}

fn push_optional_bool(params: &mut Vec<(String, String)>, key: &'static str, value: Option<bool>) {
    if let Some(value) = value {
        params.push((key.to_string(), value.to_string()));
    }
}

fn push_optional_nonempty(
    params: &mut Vec<(String, String)>,
    key: &'static str,
    values: Vec<String>,
) {
    if !values.is_empty() {
        params.push((key.to_string(), values.join(",")));
    }
}

fn join_csv(values: &[impl AsRef<str>]) -> String {
    values
        .iter()
        .map(|value| value.as_ref())
        .collect::<Vec<_>>()
        .join(",")
}

fn encode_query(value: &str) -> String {
    let mut encoded = String::new();

    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(byte as char)
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }

    encoded
}

fn parse_rate_limit_value(value: Option<&str>, default: usize) -> usize {
    value
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(default)
}

fn live_debug_enabled() -> bool {
    env::var(LIVE_DEBUG_ENV)
        .ok()
        .map(|value| {
            let value = value.trim().to_ascii_lowercase();
            value == "1" || value == "true" || value == "yes" || value == "on"
        })
        .unwrap_or(false)
}

fn response_preview(body: &str, max_chars: usize) -> String {
    let mut preview = body.chars().take(max_chars).collect::<String>();
    preview = preview.replace('\n', "\\n").replace('\r', "\\r");
    if body.chars().count() > max_chars {
        preview.push_str("...");
    }
    preview
}

fn redact_apikey_from_url(url: &str) -> String {
    if let Some((prefix, _)) = url.split_once("apikey=") {
        format!("{prefix}apikey=REDACTED")
    } else {
        url.to_string()
    }
}

fn parse_daily_csv(asset: &Asset, csv: &str) -> Result<Vec<Bar>, MarketDataError> {
    parse_price_csv(asset, csv, parse_yyyymmdd)
}

fn parse_intraday_csv(asset: &Asset, csv: &str) -> Result<Vec<Bar>, MarketDataError> {
    parse_price_csv(asset, csv, parse_yyyymmdd_hhmmss)
}

fn parse_price_csv(
    asset: &Asset,
    csv: &str,
    parse_timestamp: fn(&str) -> Result<i64, MarketDataError>,
) -> Result<Vec<Bar>, MarketDataError> {
    let mut lines = csv.lines();
    let header = lines.next().ok_or_else(|| {
        MarketDataError::Source("Alpha Vantage CSV response was empty".to_string())
    })?;

    if !header.starts_with("timestamp,open,high,low,close,volume") {
        return Err(MarketDataError::Source(format!(
            "unexpected Alpha Vantage CSV header for {}: {} | preview: {}",
            asset.symbol(),
            header,
            response_preview(csv, 600)
        )));
    }

    let mut bars = Vec::new();
    for line in lines {
        if line.trim().is_empty() {
            continue;
        }

        let columns = line.split(',').collect::<Vec<_>>();
        if columns.len() != 6 {
            return Err(MarketDataError::Source(format!(
                "unexpected Alpha Vantage CSV row for {}: {line}",
                asset.symbol()
            )));
        }

        let timestamp = parse_timestamp(columns[0])?;
        let open = parse_f64(columns[1], "open")?;
        let high = parse_f64(columns[2], "high")?;
        let low = parse_f64(columns[3], "low")?;
        let close = parse_f64(columns[4], "close")?;
        let volume = parse_f64(columns[5], "volume")?;
        bars.push(Bar::new(timestamp, open, high, low, close, volume));
    }

    bars.sort_by_key(|bar| bar.timestamp);
    Ok(bars)
}

fn parse_yyyymmdd(value: &str) -> Result<i64, MarketDataError> {
    let normalized = value.replace('-', "");
    normalized.parse::<i64>().map_err(|error| {
        MarketDataError::Source(format!(
            "failed to parse Alpha Vantage date `{value}`: {error}"
        ))
    })
}

fn parse_yyyymmdd_hhmmss(value: &str) -> Result<i64, MarketDataError> {
    let normalized = value.replace(['-', ' ', ':'], "");
    normalized.parse::<i64>().map_err(|error| {
        MarketDataError::Source(format!(
            "failed to parse Alpha Vantage datetime `{value}`: {error}"
        ))
    })
}

fn parse_f64(value: &str, field: &str) -> Result<f64, MarketDataError> {
    value.parse::<f64>().map_err(|error| {
        MarketDataError::Source(format!(
            "failed to parse Alpha Vantage field `{field}` value `{value}`: {error}"
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_daily_endpoint_with_explicit_api_key() {
        let client = AlphaVantageClient::new("test-key");

        let endpoint = client.time_series_daily(
            "IBM",
            TimeSeriesOptions {
                output_size: Some(OutputSize::Full),
                datatype: Some(DataType::Csv),
            },
        );

        assert_eq!(
            endpoint.url(),
            "https://www.alphavantage.co/query?function=TIME_SERIES_DAILY&symbol=IBM&outputsize=full&datatype=csv&apikey=test-key"
        );
    }

    #[test]
    fn encodes_query_values() {
        let client = AlphaVantageClient::new("key with spaces");

        let endpoint = client.symbol_search("BRK B", None);

        assert_eq!(
            endpoint.url(),
            "https://www.alphavantage.co/query?function=SYMBOL_SEARCH&keywords=BRK%20B&apikey=key%20with%20spaces"
        );
    }

    #[test]
    fn builds_generic_technical_indicator_endpoint() {
        let client = AlphaVantageClient::new("test-key");

        let endpoint = client.technical_indicator(
            TechnicalIndicator::Macd,
            TechnicalIndicatorOptions {
                symbol: Some("IBM".to_string()),
                interval: Some(TechnicalInterval::Daily),
                series_type: Some(SeriesType::Close),
                extra_params: vec![
                    ("fastperiod".to_string(), "12".to_string()),
                    ("slowperiod".to_string(), "26".to_string()),
                    ("signalperiod".to_string(), "9".to_string()),
                ],
                ..Default::default()
            },
        );

        assert_eq!(
            endpoint.url(),
            "https://www.alphavantage.co/query?function=MACD&symbol=IBM&interval=daily&series_type=close&fastperiod=12&slowperiod=26&signalperiod=9&apikey=test-key"
        );
    }

    #[test]
    fn parses_intraday_csv_rows() {
        let csv = "timestamp,open,high,low,close,volume\n2026-04-29 15:30:00,100.0,101.0,99.0,100.5,12345\n";
        let bars = parse_intraday_csv(&Asset::new("IBM"), csv).unwrap();

        assert_eq!(bars.len(), 1);
        assert_eq!(bars[0].timestamp, 20260429153000);
        assert_eq!(bars[0].close, 100.5);
    }

    #[test]
    fn parses_rate_limit_values_with_defaults() {
        assert_eq!(
            parse_rate_limit_value(Some("25"), DEFAULT_CALLS_PER_MINUTE),
            25
        );
        assert_eq!(
            parse_rate_limit_value(Some("0"), DEFAULT_CALLS_PER_MINUTE),
            DEFAULT_CALLS_PER_MINUTE
        );
        assert_eq!(
            parse_rate_limit_value(Some("invalid"), DEFAULT_CALLS_PER_SECOND),
            DEFAULT_CALLS_PER_SECOND
        );
        assert_eq!(
            parse_rate_limit_value(None, DEFAULT_CALLS_PER_SECOND),
            DEFAULT_CALLS_PER_SECOND
        );
    }

    #[test]
    fn second_rate_limit_waits_when_window_is_full() {
        let mut limiter = AlphaVantageRateLimiter::new(20, 2);
        let now = Instant::now();

        assert_eq!(limiter.acquire_or_wait(now), None);
        assert_eq!(
            limiter.acquire_or_wait(now + Duration::from_millis(100)),
            None
        );

        let wait = limiter
            .acquire_or_wait(now + Duration::from_millis(200))
            .expect("expected second-window wait");
        assert!(wait <= Duration::from_millis(800));
        assert!(wait > Duration::from_millis(0));
    }

    #[test]
    fn minute_rate_limit_waits_when_window_is_full() {
        let mut limiter = AlphaVantageRateLimiter::new(2, 5);
        let now = Instant::now();

        assert_eq!(limiter.acquire_or_wait(now), None);
        assert_eq!(limiter.acquire_or_wait(now + Duration::from_secs(10)), None);

        let wait = limiter
            .acquire_or_wait(now + Duration::from_secs(20))
            .expect("expected minute-window wait");
        assert!(wait <= Duration::from_secs(40));
        assert!(wait > Duration::from_secs(0));
    }
}

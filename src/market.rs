use std::collections::HashMap;
use std::error::Error;
use std::fmt;

/// A tradable or reference asset used by screeners, indicators, and backtests.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Asset {
    symbol: String,
}

impl Asset {
    /// Creates an asset from a market symbol.
    pub fn new(symbol: impl Into<String>) -> Self {
        Self {
            symbol: symbol.into().to_uppercase(),
        }
    }

    /// Returns the normalized market symbol.
    pub fn symbol(&self) -> &str {
        &self.symbol
    }
}

impl From<&str> for Asset {
    fn from(symbol: &str) -> Self {
        Self::new(symbol)
    }
}

impl From<String> for Asset {
    fn from(symbol: String) -> Self {
        Self::new(symbol)
    }
}

/// A group of assets that can be screened or backtested.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetUniverse {
    assets: Vec<Asset>,
}

impl AssetUniverse {
    /// Creates an asset universe from already-normalized asset objects.
    pub fn new(assets: Vec<Asset>) -> Self {
        Self { assets }
    }

    /// Creates an asset universe from market symbols.
    pub fn from_symbols<I, S>(symbols: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            assets: symbols.into_iter().map(Asset::new).collect(),
        }
    }

    /// Keeps only the first `limit` assets, useful for quick S&P 500 slices.
    pub fn take(mut self, limit: usize) -> Self {
        self.assets.truncate(limit);
        self
    }

    /// Returns the assets in evaluation order.
    pub fn assets(&self) -> &[Asset] {
        &self.assets
    }

    pub(crate) fn into_assets(self) -> Vec<Asset> {
        self.assets
    }
}

impl From<Vec<Asset>> for AssetUniverse {
    fn from(assets: Vec<Asset>) -> Self {
        Self::new(assets)
    }
}

impl From<Vec<&str>> for AssetUniverse {
    fn from(symbols: Vec<&str>) -> Self {
        Self::from_symbols(symbols)
    }
}

impl From<Vec<String>> for AssetUniverse {
    fn from(symbols: Vec<String>) -> Self {
        Self::from_symbols(symbols)
    }
}

/// Bar frequency used by price data and indicator definitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TimeFrame {
    Minutes(u16),
    Hourly,
    Daily,
    Weekly,
    Monthly,
}

impl TimeFrame {
    /// Convenience constructor for minute-based time frames.
    pub fn minutes(value: u16) -> Self {
        Self::Minutes(value)
    }
}

/// One OHLCV price bar. Timestamps are caller-defined but should be sortable.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bar {
    pub timestamp: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

impl Bar {
    /// Creates an OHLCV bar.
    pub fn new(timestamp: i64, open: f64, high: f64, low: f64, close: f64, volume: f64) -> Self {
        Self {
            timestamp,
            open,
            high,
            low,
            close,
            volume,
        }
    }
}

/// Ordered price history for one asset and time frame.
#[derive(Debug, Clone, PartialEq)]
pub struct PriceSeries {
    asset: Asset,
    timeframe: TimeFrame,
    bars: Vec<Bar>,
}

impl PriceSeries {
    /// Creates a price series and sorts bars from oldest to newest.
    pub fn new(asset: Asset, timeframe: TimeFrame, mut bars: Vec<Bar>) -> Self {
        bars.sort_by_key(|bar| bar.timestamp);
        Self {
            asset,
            timeframe,
            bars,
        }
    }

    /// Returns the asset attached to this series.
    pub fn asset(&self) -> &Asset {
        &self.asset
    }

    /// Returns the series time frame.
    pub fn timeframe(&self) -> TimeFrame {
        self.timeframe
    }

    /// Returns bars from oldest to newest.
    pub fn bars(&self) -> &[Bar] {
        &self.bars
    }

    /// Returns the latest bar timestamp, if the series is non-empty.
    pub fn latest_timestamp(&self) -> Option<i64> {
        self.bars.last().map(|bar| bar.timestamp)
    }

    /// Returns the close price at or before `timestamp`.
    pub fn close_at_or_before(&self, timestamp: i64) -> Option<f64> {
        self.bars
            .iter()
            .rfind(|bar| bar.timestamp <= timestamp)
            .map(|bar| bar.close)
    }
}

/// Data-loading errors shared by screeners and backtests.
#[derive(Debug, Clone, PartialEq)]
pub enum MarketDataError {
    MissingSeries {
        symbol: String,
        timeframe: TimeFrame,
    },
    MissingValue {
        symbol: String,
        timestamp: i64,
    },
    Source(String),
}

impl fmt::Display for MarketDataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingSeries { symbol, timeframe } => {
                write!(f, "missing price series for {symbol} at {timeframe:?}")
            }
            Self::MissingValue { symbol, timestamp } => {
                write!(
                    f,
                    "missing market value for {symbol} at timestamp {timestamp}"
                )
            }
            Self::Source(message) => f.write_str(message),
        }
    }
}

impl Error for MarketDataError {}

/// Synchronous price-history source used by screeners and backtests.
pub trait MarketDataSource {
    /// Loads at least `lookback` bars for `asset` and `timeframe`, oldest to newest.
    fn load_price_history(
        &self,
        asset: &Asset,
        timeframe: TimeFrame,
        lookback: usize,
    ) -> Result<PriceSeries, MarketDataError>;
}

/// In-memory data source for tests and local experiments.
#[derive(Debug, Clone, Default)]
pub struct InMemoryDataSource {
    series: HashMap<(String, TimeFrame), PriceSeries>,
}

impl InMemoryDataSource {
    /// Creates an empty in-memory source.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds or replaces a series.
    pub fn insert(&mut self, series: PriceSeries) {
        self.series.insert(
            (series.asset().symbol().to_string(), series.timeframe()),
            series,
        );
    }
}

impl MarketDataSource for InMemoryDataSource {
    fn load_price_history(
        &self,
        asset: &Asset,
        timeframe: TimeFrame,
        _lookback: usize,
    ) -> Result<PriceSeries, MarketDataError> {
        self.series
            .get(&(asset.symbol().to_string(), timeframe))
            .cloned()
            .ok_or_else(|| MarketDataError::MissingSeries {
                symbol: asset.symbol().to_string(),
                timeframe,
            })
    }
}

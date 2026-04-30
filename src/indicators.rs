use std::collections::{HashMap, HashSet};
use std::ops::{BitAnd, BitOr, Not};

use crate::market::{Asset, Bar, MarketDataError, MarketDataSource, PriceSeries, TimeFrame};

/// Selects whether an indicator uses the current target asset or a fixed symbol.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum AssetScope {
    Target,
    Symbol(String),
}

impl AssetScope {
    fn resolve<'a>(&'a self, target: &'a Asset) -> &'a str {
        match self {
            Self::Target => target.symbol(),
            Self::Symbol(symbol) => symbol,
        }
    }
}

/// Indicator definition shared by screeners and backtests.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Indicator {
    scope: AssetScope,
    kind: IndicatorKind,
    timeframe: TimeFrame,
}

impl Indicator {
    /// Pins this indicator to `symbol` instead of the current target asset.
    pub fn for_symbol(mut self, symbol: impl Into<String>) -> Self {
        self.scope = AssetScope::Symbol(symbol.into().to_uppercase());
        self
    }

    /// Builds a rule that is true when this indicator is greater than `rhs`.
    pub fn greater_than(self, rhs: impl Into<NumericExpr>) -> SignalRule {
        SignalRule::greater_than(self, rhs)
    }

    /// Builds a rule that is true when this indicator is less than `rhs`.
    pub fn less_than(self, rhs: impl Into<NumericExpr>) -> SignalRule {
        SignalRule::less_than(self, rhs)
    }

    /// Builds a rule that is true when this indicator crosses below `rhs`.
    pub fn crosses_below(self, rhs: impl Into<NumericExpr>) -> SignalRule {
        SignalRule::crosses_below(self, rhs)
    }

    /// Builds a rule that is true when this indicator crosses above `rhs`.
    pub fn crosses_above(self, rhs: impl Into<NumericExpr>) -> SignalRule {
        SignalRule::crosses_above(self, rhs)
    }

    fn min_bars(&self) -> usize {
        match self.kind {
            IndicatorKind::Close => 1,
            IndicatorKind::Sma { period }
            | IndicatorKind::Ema { period }
            | IndicatorKind::Rsi { period } => period + 1,
        }
    }

    fn symbol_for<'a>(&'a self, target: &'a Asset) -> &'a str {
        self.scope.resolve(target)
    }

    pub(crate) fn timeframe(&self) -> TimeFrame {
        self.timeframe
    }

    pub(crate) fn label(&self) -> String {
        match &self.kind {
            IndicatorKind::Close => format!("close({:?})", self.timeframe),
            IndicatorKind::Sma { period } => format!("sma({}, {:?})", period, self.timeframe),
            IndicatorKind::Ema { period } => format!("ema({}, {:?})", period, self.timeframe),
            IndicatorKind::Rsi { period } => format!("rsi({}, {:?})", period, self.timeframe),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum IndicatorKind {
    Close,
    Sma { period: usize },
    Ema { period: usize },
    Rsi { period: usize },
}

/// Creates a close-price indicator for the current target asset.
pub fn close(timeframe: TimeFrame) -> Indicator {
    Indicator {
        scope: AssetScope::Target,
        kind: IndicatorKind::Close,
        timeframe,
    }
}

/// Creates a close-price indicator pinned to a specific symbol.
pub fn close_for(timeframe: TimeFrame, symbol: impl Into<String>) -> Indicator {
    close(timeframe).for_symbol(symbol)
}

/// Creates a simple moving average indicator for the current target asset.
pub fn sma(period: usize, timeframe: TimeFrame) -> Indicator {
    Indicator {
        scope: AssetScope::Target,
        kind: IndicatorKind::Sma { period },
        timeframe,
    }
}

/// Creates a simple moving average indicator pinned to a specific symbol.
pub fn sma_for(period: usize, timeframe: TimeFrame, symbol: impl Into<String>) -> Indicator {
    sma(period, timeframe).for_symbol(symbol)
}

/// Creates an exponential moving average indicator for the current target asset.
pub fn ema(period: usize, timeframe: TimeFrame) -> Indicator {
    Indicator {
        scope: AssetScope::Target,
        kind: IndicatorKind::Ema { period },
        timeframe,
    }
}

/// Creates an exponential moving average indicator pinned to a specific symbol.
pub fn ema_for(period: usize, timeframe: TimeFrame, symbol: impl Into<String>) -> Indicator {
    ema(period, timeframe).for_symbol(symbol)
}

/// Creates a relative strength index indicator for the current target asset.
pub fn rsi(period: usize, timeframe: TimeFrame) -> Indicator {
    Indicator {
        scope: AssetScope::Target,
        kind: IndicatorKind::Rsi { period },
        timeframe,
    }
}

/// Creates a relative strength index indicator pinned to a specific symbol.
pub fn rsi_for(period: usize, timeframe: TimeFrame, symbol: impl Into<String>) -> Indicator {
    rsi(period, timeframe).for_symbol(symbol)
}

/// Numeric value used inside a signal rule.
#[derive(Debug, Clone, PartialEq)]
pub enum NumericExpr {
    Indicator(Indicator),
    Constant(f64),
}

impl From<Indicator> for NumericExpr {
    fn from(indicator: Indicator) -> Self {
        Self::Indicator(indicator)
    }
}

impl From<f64> for NumericExpr {
    fn from(value: f64) -> Self {
        Self::Constant(value)
    }
}

impl From<i32> for NumericExpr {
    fn from(value: i32) -> Self {
        Self::Constant(value as f64)
    }
}

impl From<usize> for NumericExpr {
    fn from(value: usize) -> Self {
        Self::Constant(value as f64)
    }
}

/// Boolean signal rule shared by screeners and strategy entry/exit logic.
#[derive(Debug, Clone, PartialEq)]
pub enum SignalRule {
    GreaterThan(NumericExpr, NumericExpr),
    LessThan(NumericExpr, NumericExpr),
    CrossesBelow(NumericExpr, NumericExpr),
    CrossesAbove(NumericExpr, NumericExpr),
    And(Box<SignalRule>, Box<SignalRule>),
    Or(Box<SignalRule>, Box<SignalRule>),
    Not(Box<SignalRule>),
}

impl SignalRule {
    /// Builds a greater-than rule.
    pub fn greater_than(lhs: impl Into<NumericExpr>, rhs: impl Into<NumericExpr>) -> Self {
        Self::GreaterThan(lhs.into(), rhs.into())
    }

    /// Builds a less-than rule.
    pub fn less_than(lhs: impl Into<NumericExpr>, rhs: impl Into<NumericExpr>) -> Self {
        Self::LessThan(lhs.into(), rhs.into())
    }

    /// Builds a crosses-below rule using current and previous values.
    pub fn crosses_below(lhs: impl Into<NumericExpr>, rhs: impl Into<NumericExpr>) -> Self {
        Self::CrossesBelow(lhs.into(), rhs.into())
    }

    /// Builds a crosses-above rule using current and previous values.
    pub fn crosses_above(lhs: impl Into<NumericExpr>, rhs: impl Into<NumericExpr>) -> Self {
        Self::CrossesAbove(lhs.into(), rhs.into())
    }

    /// Combines two rules with logical AND.
    pub fn and(self, rhs: SignalRule) -> Self {
        Self::And(Box::new(self), Box::new(rhs))
    }

    /// Combines two rules with logical OR.
    pub fn or(self, rhs: SignalRule) -> Self {
        Self::Or(Box::new(self), Box::new(rhs))
    }

    /// Negates this rule.
    pub fn negate(self) -> Self {
        Self::Not(Box::new(self))
    }

    pub(crate) fn collect_indicators<'a>(&'a self, indicators: &mut Vec<&'a Indicator>) {
        match self {
            Self::GreaterThan(lhs, rhs)
            | Self::LessThan(lhs, rhs)
            | Self::CrossesBelow(lhs, rhs)
            | Self::CrossesAbove(lhs, rhs) => {
                lhs.collect_indicators(indicators);
                rhs.collect_indicators(indicators);
            }
            Self::And(lhs, rhs) | Self::Or(lhs, rhs) => {
                lhs.collect_indicators(indicators);
                rhs.collect_indicators(indicators);
            }
            Self::Not(rule) => rule.collect_indicators(indicators),
        }
    }

    pub(crate) fn evaluate(&self, ctx: &EvaluationContext<'_>) -> Result<bool, MarketDataError> {
        match self {
            Self::GreaterThan(lhs, rhs) => match (lhs.value(ctx, 0)?, rhs.value(ctx, 0)?) {
                (Some(lhs), Some(rhs)) => Ok(lhs > rhs),
                _ => Ok(false),
            },
            Self::LessThan(lhs, rhs) => match (lhs.value(ctx, 0)?, rhs.value(ctx, 0)?) {
                (Some(lhs), Some(rhs)) => Ok(lhs < rhs),
                _ => Ok(false),
            },
            Self::CrossesBelow(lhs, rhs) => {
                match (
                    lhs.value(ctx, 1)?,
                    rhs.value(ctx, 1)?,
                    lhs.value(ctx, 0)?,
                    rhs.value(ctx, 0)?,
                ) {
                    (
                        Some(previous_lhs),
                        Some(previous_rhs),
                        Some(current_lhs),
                        Some(current_rhs),
                    ) => Ok(previous_lhs >= previous_rhs && current_lhs < current_rhs),
                    _ => Ok(false),
                }
            }
            Self::CrossesAbove(lhs, rhs) => {
                match (
                    lhs.value(ctx, 1)?,
                    rhs.value(ctx, 1)?,
                    lhs.value(ctx, 0)?,
                    rhs.value(ctx, 0)?,
                ) {
                    (
                        Some(previous_lhs),
                        Some(previous_rhs),
                        Some(current_lhs),
                        Some(current_rhs),
                    ) => Ok(previous_lhs <= previous_rhs && current_lhs > current_rhs),
                    _ => Ok(false),
                }
            }
            Self::And(lhs, rhs) => Ok(lhs.evaluate(ctx)? && rhs.evaluate(ctx)?),
            Self::Or(lhs, rhs) => Ok(lhs.evaluate(ctx)? || rhs.evaluate(ctx)?),
            Self::Not(rule) => Ok(!rule.evaluate(ctx)?),
        }
    }
}

impl BitAnd for SignalRule {
    type Output = Self;

    fn bitand(self, rhs: Self) -> Self::Output {
        self.and(rhs)
    }
}

impl BitOr for SignalRule {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        self.or(rhs)
    }
}

impl Not for SignalRule {
    type Output = Self;

    fn not(self) -> Self::Output {
        self.negate()
    }
}

impl NumericExpr {
    fn collect_indicators<'a>(&'a self, indicators: &mut Vec<&'a Indicator>) {
        if let Self::Indicator(indicator) = self {
            indicators.push(indicator);
        }
    }

    fn value(
        &self,
        ctx: &EvaluationContext<'_>,
        offset: usize,
    ) -> Result<Option<f64>, MarketDataError> {
        match self {
            Self::Constant(value) => Ok(Some(*value)),
            Self::Indicator(indicator) => ctx.indicator_value(indicator, offset),
        }
    }
}

/// Prepared prices and indicator values required by one or more rules.
#[derive(Debug, Clone, Default)]
pub struct PreparedData {
    prices: HashMap<SeriesKey, PriceSeries>,
    values: HashMap<IndicatorKey, Vec<IndicatorPoint>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PreparedCandleSeries {
    pub asset: Asset,
    pub timeframe: TimeFrame,
    pub bars: Vec<Bar>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PreparedIndicatorValue {
    pub timestamp: i64,
    pub value: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PreparedIndicatorSeries {
    pub asset: Asset,
    pub timeframe: TimeFrame,
    pub label: String,
    pub values: Vec<PreparedIndicatorValue>,
}

impl PreparedData {
    /// Returns the latest timestamp available for `asset` across `timeframes`.
    pub fn latest_timestamp(&self, asset: &Asset, timeframes: &[TimeFrame]) -> Option<i64> {
        timeframes
            .iter()
            .filter_map(|timeframe| {
                self.prices
                    .get(&SeriesKey::new(asset.symbol(), *timeframe))
                    .and_then(PriceSeries::latest_timestamp)
            })
            .max()
    }

    /// Returns the close price for `asset` and `timeframe` at or before `timestamp`.
    pub fn close_at_or_before(
        &self,
        asset: &Asset,
        timeframe: TimeFrame,
        timestamp: i64,
    ) -> Result<f64, MarketDataError> {
        let series = self
            .prices
            .get(&SeriesKey::new(asset.symbol(), timeframe))
            .ok_or_else(|| MarketDataError::MissingSeries {
                symbol: asset.symbol().to_string(),
                timeframe,
            })?;

        series
            .close_at_or_before(timestamp)
            .ok_or_else(|| MarketDataError::MissingValue {
                symbol: asset.symbol().to_string(),
                timestamp,
            })
    }

    /// Returns timestamps from the chosen price series.
    pub fn timestamps(
        &self,
        asset: &Asset,
        timeframe: TimeFrame,
    ) -> Result<Vec<i64>, MarketDataError> {
        let series = self
            .prices
            .get(&SeriesKey::new(asset.symbol(), timeframe))
            .ok_or_else(|| MarketDataError::MissingSeries {
                symbol: asset.symbol().to_string(),
                timeframe,
            })?;

        Ok(series.bars().iter().map(|bar| bar.timestamp).collect())
    }

    pub fn candle_series(&self) -> Vec<PreparedCandleSeries> {
        let mut candles = self
            .prices
            .values()
            .map(|series| PreparedCandleSeries {
                asset: series.asset().clone(),
                timeframe: series.timeframe(),
                bars: series.bars().to_vec(),
            })
            .collect::<Vec<_>>();

        candles.sort_by(|left, right| {
            left.asset
                .symbol()
                .cmp(right.asset.symbol())
                .then(left.timeframe.cmp(&right.timeframe))
        });
        candles
    }

    pub fn indicator_series(&self) -> Vec<PreparedIndicatorSeries> {
        let mut indicators = self
            .values
            .iter()
            .map(|(key, values)| PreparedIndicatorSeries {
                asset: Asset::new(key.symbol.clone()),
                timeframe: key.indicator.timeframe(),
                label: key.indicator.label(),
                values: values
                    .iter()
                    .map(|value| PreparedIndicatorValue {
                        timestamp: value.timestamp,
                        value: value.value,
                    })
                    .collect(),
            })
            .collect::<Vec<_>>();

        indicators.sort_by(|left, right| {
            left.asset
                .symbol()
                .cmp(right.asset.symbol())
                .then(left.timeframe.cmp(&right.timeframe))
                .then(left.label.cmp(&right.label))
        });
        indicators
    }
}

/// Evaluation context for one target asset and timestamp.
pub struct EvaluationContext<'a> {
    target: &'a Asset,
    timestamp: i64,
    data: &'a PreparedData,
}

impl<'a> EvaluationContext<'a> {
    /// Creates an evaluation context for one target asset and timestamp.
    pub fn new(target: &'a Asset, timestamp: i64, data: &'a PreparedData) -> Self {
        Self {
            target,
            timestamp,
            data,
        }
    }

    fn indicator_value(
        &self,
        indicator: &Indicator,
        offset: usize,
    ) -> Result<Option<f64>, MarketDataError> {
        let symbol = indicator.symbol_for(self.target);
        let key = IndicatorKey::new(symbol, indicator.clone());
        let values = self
            .data
            .values
            .get(&key)
            .ok_or_else(|| MarketDataError::MissingSeries {
                symbol: symbol.to_string(),
                timeframe: indicator.timeframe(),
            })?;

        Ok(values
            .iter()
            .rev()
            .filter(|point| point.timestamp <= self.timestamp)
            .nth(offset)
            .and_then(|point| point.value))
    }
}

/// Loads required price series and precomputes indicator values.
pub fn prepare_data<S>(
    source: &S,
    target_assets: &[Asset],
    rules: &[&SignalRule],
    extra_series: &[(Asset, TimeFrame, usize)],
) -> Result<PreparedData, MarketDataError>
where
    S: MarketDataSource + ?Sized,
{
    let mut requests: HashMap<SeriesKey, usize> = HashMap::new();
    let mut indicators = Vec::new();

    for rule in rules {
        rule.collect_indicators(&mut indicators);
    }

    for indicator in indicators {
        let assets = resolve_assets(indicator, target_assets);
        for asset in assets {
            let key = SeriesKey::new(asset.symbol(), indicator.timeframe());
            let lookback = indicator.min_bars();
            requests
                .entry(key)
                .and_modify(|existing| *existing = (*existing).max(lookback))
                .or_insert(lookback);
        }
    }

    for (asset, timeframe, lookback) in extra_series {
        requests
            .entry(SeriesKey::new(asset.symbol(), *timeframe))
            .and_modify(|existing| *existing = (*existing).max(*lookback))
            .or_insert(*lookback);
    }

    let mut data = PreparedData::default();
    for (key, lookback) in requests {
        let asset = Asset::new(key.symbol.clone());
        let series = source.load_price_history(&asset, key.timeframe, lookback)?;
        data.prices.insert(key, series);
    }

    let mut computed = HashSet::new();
    for rule in rules {
        let mut rule_indicators = Vec::new();
        rule.collect_indicators(&mut rule_indicators);
        for indicator in rule_indicators {
            for asset in resolve_assets(indicator, target_assets) {
                let indicator_key = IndicatorKey::new(asset.symbol(), indicator.clone());
                if computed.insert(indicator_key.clone()) {
                    let series_key = SeriesKey::new(asset.symbol(), indicator.timeframe());
                    let series = data.prices.get(&series_key).ok_or_else(|| {
                        MarketDataError::MissingSeries {
                            symbol: asset.symbol().to_string(),
                            timeframe: indicator.timeframe(),
                        }
                    })?;
                    data.values
                        .insert(indicator_key, compute_indicator(indicator, series));
                }
            }
        }
    }

    Ok(data)
}

fn resolve_assets(indicator: &Indicator, target_assets: &[Asset]) -> Vec<Asset> {
    match &indicator.scope {
        AssetScope::Target => target_assets.to_vec(),
        AssetScope::Symbol(symbol) => vec![Asset::new(symbol.clone())],
    }
}

fn compute_indicator(indicator: &Indicator, series: &PriceSeries) -> Vec<IndicatorPoint> {
    let closes = series
        .bars()
        .iter()
        .map(|bar| bar.close)
        .collect::<Vec<_>>();
    let values = match indicator.kind {
        IndicatorKind::Close => closes.iter().map(|close| Some(*close)).collect(),
        IndicatorKind::Sma { period } => simple_moving_average(&closes, period),
        IndicatorKind::Ema { period } => exponential_moving_average(&closes, period),
        IndicatorKind::Rsi { period } => relative_strength_index(&closes, period),
    };

    series
        .bars()
        .iter()
        .zip(values)
        .map(|(bar, value)| IndicatorPoint {
            timestamp: bar.timestamp,
            value,
        })
        .collect()
}

fn simple_moving_average(values: &[f64], period: usize) -> Vec<Option<f64>> {
    let mut output = vec![None; values.len()];
    if period == 0 {
        return output;
    }

    let mut sum = 0.0;
    for index in 0..values.len() {
        sum += values[index];
        if index >= period {
            sum -= values[index - period];
        }
        if index + 1 >= period {
            output[index] = Some(sum / period as f64);
        }
    }
    output
}

fn exponential_moving_average(values: &[f64], period: usize) -> Vec<Option<f64>> {
    let mut output = vec![None; values.len()];
    if period == 0 || values.is_empty() {
        return output;
    }

    let alpha = 2.0 / (period as f64 + 1.0);
    let mut ema = values[0];
    for (index, value) in values.iter().enumerate() {
        ema = if index == 0 {
            *value
        } else {
            alpha * value + (1.0 - alpha) * ema
        };
        output[index] = Some(ema);
    }
    output
}

fn relative_strength_index(values: &[f64], period: usize) -> Vec<Option<f64>> {
    let mut output = vec![None; values.len()];
    if period == 0 || values.len() <= period {
        return output;
    }

    let mut gains = 0.0;
    let mut losses = 0.0;
    for index in 1..=period {
        let change = values[index] - values[index - 1];
        if change >= 0.0 {
            gains += change;
        } else {
            losses -= change;
        }
    }

    let mut average_gain = gains / period as f64;
    let mut average_loss = losses / period as f64;
    output[period] = Some(rsi_from_averages(average_gain, average_loss));

    for index in period + 1..values.len() {
        let change = values[index] - values[index - 1];
        let gain = change.max(0.0);
        let loss = (-change).max(0.0);
        average_gain = (average_gain * (period as f64 - 1.0) + gain) / period as f64;
        average_loss = (average_loss * (period as f64 - 1.0) + loss) / period as f64;
        output[index] = Some(rsi_from_averages(average_gain, average_loss));
    }

    output
}

fn rsi_from_averages(average_gain: f64, average_loss: f64) -> f64 {
    if average_loss == 0.0 {
        100.0
    } else {
        let relative_strength = average_gain / average_loss;
        100.0 - (100.0 / (1.0 + relative_strength))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct SeriesKey {
    symbol: String,
    timeframe: TimeFrame,
}

impl SeriesKey {
    fn new(symbol: impl Into<String>, timeframe: TimeFrame) -> Self {
        Self {
            symbol: symbol.into().to_uppercase(),
            timeframe,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct IndicatorKey {
    symbol: String,
    indicator: Indicator,
}

impl IndicatorKey {
    fn new(symbol: impl Into<String>, indicator: Indicator) -> Self {
        Self {
            symbol: symbol.into().to_uppercase(),
            indicator,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct IndicatorPoint {
    timestamp: i64,
    value: Option<f64>,
}

#[allow(dead_code)]
fn _keep_bar_import_for_docs(_: Bar) {}

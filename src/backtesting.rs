use std::collections::{BTreeSet, HashMap};

use crate::indicators::{
    EvaluationContext, PreparedCandleSeries, PreparedIndicatorSeries, SignalRule, prepare_data,
};
use crate::market::{Asset, AssetUniverse, MarketDataError, MarketDataSource, TimeFrame};

/// Long-only strategy using shared asset and indicator rule objects.
#[derive(Debug, Clone)]
pub struct Strategy {
    targets: Vec<Asset>,
    buy_logic: SignalRule,
    sell_logic: SignalRule,
    primary_timeframe: TimeFrame,
    history_bars: usize,
    data: Option<crate::indicators::PreparedData>,
}

impl Strategy {
    /// Creates a strategy for `targets` with entry and exit rules.
    pub fn new(
        targets: impl Into<AssetUniverse>,
        buy_logic: SignalRule,
        sell_logic: SignalRule,
    ) -> Self {
        Self {
            targets: targets.into().into_assets(),
            buy_logic,
            sell_logic,
            primary_timeframe: TimeFrame::Daily,
            history_bars: 1,
            data: None,
        }
    }

    /// Sets the time frame used for backtest iteration and trade prices.
    pub fn with_primary_timeframe(mut self, timeframe: TimeFrame) -> Self {
        self.primary_timeframe = timeframe;
        self
    }

    /// Sets how many bars of the primary time frame should be loaded for the backtest.
    pub fn with_history_bars(mut self, history_bars: usize) -> Self {
        self.history_bars = history_bars.max(1);
        self
    }

    /// Loads required price histories and precomputes indicators for all rules.
    pub fn initialize<S>(&mut self, source: &S) -> Result<(), MarketDataError>
    where
        S: MarketDataSource + ?Sized,
    {
        let close_requirements = self
            .targets
            .iter()
            .cloned()
            .map(|asset| (asset, self.primary_timeframe, self.history_bars))
            .collect::<Vec<_>>();
        let data = prepare_data(
            source,
            &self.targets,
            &[&self.buy_logic, &self.sell_logic],
            &close_requirements,
        )?;
        self.data = Some(data);
        Ok(())
    }

    /// Runs the initialized long-only backtest.
    pub fn run(&self) -> Result<BacktestReport, MarketDataError> {
        let data = self
            .data
            .as_ref()
            .ok_or_else(|| MarketDataError::Source("strategy must be initialized".to_string()))?;
        let mut trades = Vec::new();
        let mut logs = Vec::new();
        let mut open_positions = HashMap::new();

        for asset in &self.targets {
            let timestamps = data.timestamps(asset, self.primary_timeframe)?;
            let mut position: Option<OpenPosition> = None;

            for timestamp in timestamps {
                let ctx = EvaluationContext::new(asset, timestamp, data);
                let close = data.close_at_or_before(asset, self.primary_timeframe, timestamp)?;

                match &position {
                    None if self.buy_logic.evaluate(&ctx)? => {
                        position = Some(OpenPosition {
                            asset: asset.clone(),
                            entry_time: timestamp,
                            entry_price: close,
                        });
                        logs.push(BacktestLog {
                            timestamp,
                            asset: Some(asset.clone()),
                            event: BacktestLogEvent::Buy,
                            message: format!("entered long {} at {}", asset.symbol(), close),
                        });
                    }
                    Some(open) if self.sell_logic.evaluate(&ctx)? => {
                        trades.push(Trade {
                            asset: asset.clone(),
                            entry_time: open.entry_time,
                            exit_time: timestamp,
                            entry_price: open.entry_price,
                            exit_price: close,
                            return_pct: (close - open.entry_price) / open.entry_price,
                        });
                        logs.push(BacktestLog {
                            timestamp,
                            asset: Some(asset.clone()),
                            event: BacktestLogEvent::Sell,
                            message: format!("exited long {} at {}", asset.symbol(), close),
                        });
                        position = None;
                    }
                    _ => {}
                }
            }

            if let Some(open) = position {
                logs.push(BacktestLog {
                    timestamp: open.entry_time,
                    asset: Some(open.asset.clone()),
                    event: BacktestLogEvent::OpenPosition,
                    message: format!(
                        "carried open long {} from {} at {}",
                        open.asset.symbol(),
                        open.entry_time,
                        open.entry_price
                    ),
                });
                open_positions.insert(asset.symbol().to_string(), open);
            }
        }

        let open_positions = open_positions.into_values().collect::<Vec<_>>();
        let equity_curve = build_equity_curve(
            data,
            &self.targets,
            self.primary_timeframe,
            &trades,
            &open_positions,
        )?;
        let stats = build_stats(&equity_curve, &trades, &open_positions);

        Ok(BacktestReport {
            equity_curve,
            trades,
            candles: data.candle_series(),
            indicators: data.indicator_series(),
            stats,
            logs,
        })
    }
}

/// One completed long trade.
#[derive(Debug, Clone, PartialEq)]
pub struct Trade {
    pub asset: Asset,
    pub entry_time: i64,
    pub exit_time: i64,
    pub entry_price: f64,
    pub exit_price: f64,
    pub return_pct: f64,
}

/// One still-open long position at the end of a backtest.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenPosition {
    pub asset: Asset,
    pub entry_time: i64,
    pub entry_price: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EquityPoint {
    pub timestamp: i64,
    pub equity: f64,
    pub realized_pnl: f64,
    pub unrealized_pnl: f64,
    pub open_positions: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BacktestLogEvent {
    Buy,
    Sell,
    OpenPosition,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BacktestLog {
    pub timestamp: i64,
    pub asset: Option<Asset>,
    pub event: BacktestLogEvent,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BacktestStats {
    pub total_trades: usize,
    pub winning_trades: usize,
    pub losing_trades: usize,
    pub open_positions: usize,
    pub win_rate: f64,
    pub realized_pnl: f64,
    pub unrealized_pnl: f64,
    pub total_pnl: f64,
    pub average_trade_return_pct: f64,
    pub max_drawdown: f64,
}

impl Default for BacktestStats {
    fn default() -> Self {
        Self {
            total_trades: 0,
            winning_trades: 0,
            losing_trades: 0,
            open_positions: 0,
            win_rate: 0.0,
            realized_pnl: 0.0,
            unrealized_pnl: 0.0,
            total_pnl: 0.0,
            average_trade_return_pct: 0.0,
            max_drawdown: 0.0,
        }
    }
}

/// Backtest output including trades, candles, indicators, stats, and logs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BacktestReport {
    pub equity_curve: Vec<EquityPoint>,
    pub trades: Vec<Trade>,
    pub candles: Vec<PreparedCandleSeries>,
    pub indicators: Vec<PreparedIndicatorSeries>,
    pub stats: BacktestStats,
    pub logs: Vec<BacktestLog>,
}

fn build_equity_curve(
    data: &crate::indicators::PreparedData,
    targets: &[Asset],
    timeframe: TimeFrame,
    trades: &[Trade],
    open_positions: &[OpenPosition],
) -> Result<Vec<EquityPoint>, MarketDataError> {
    let mut timestamps = BTreeSet::new();
    for asset in targets {
        for timestamp in data.timestamps(asset, timeframe)? {
            timestamps.insert(timestamp);
        }
    }

    let mut curve = Vec::new();
    for timestamp in timestamps {
        let realized_pnl = trades
            .iter()
            .filter(|trade| trade.exit_time <= timestamp)
            .map(|trade| trade.exit_price - trade.entry_price)
            .sum::<f64>();

        let trade_unrealized = trades
            .iter()
            .filter(|trade| trade.entry_time <= timestamp && timestamp < trade.exit_time)
            .map(|trade| {
                data.close_at_or_before(&trade.asset, timeframe, timestamp)
                    .map(|close| close - trade.entry_price)
            })
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .sum::<f64>();

        let open_unrealized = open_positions
            .iter()
            .filter(|position| position.entry_time <= timestamp)
            .map(|position| {
                data.close_at_or_before(&position.asset, timeframe, timestamp)
                    .map(|close| close - position.entry_price)
            })
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .sum::<f64>();

        let open_trade_count = trades
            .iter()
            .filter(|trade| trade.entry_time <= timestamp && timestamp < trade.exit_time)
            .count()
            + open_positions
                .iter()
                .filter(|position| position.entry_time <= timestamp)
                .count();
        let unrealized_pnl = trade_unrealized + open_unrealized;

        curve.push(EquityPoint {
            timestamp,
            equity: realized_pnl + unrealized_pnl,
            realized_pnl,
            unrealized_pnl,
            open_positions: open_trade_count,
        });
    }

    Ok(curve)
}

fn build_stats(
    equity_curve: &[EquityPoint],
    trades: &[Trade],
    open_positions: &[OpenPosition],
) -> BacktestStats {
    let winning_trades = trades.iter().filter(|trade| trade.return_pct > 0.0).count();
    let losing_trades = trades.iter().filter(|trade| trade.return_pct < 0.0).count();
    let average_trade_return_pct = if trades.is_empty() {
        0.0
    } else {
        trades.iter().map(|trade| trade.return_pct).sum::<f64>() / trades.len() as f64
    };
    let realized_pnl = trades
        .iter()
        .map(|trade| trade.exit_price - trade.entry_price)
        .sum::<f64>();
    let unrealized_pnl = equity_curve
        .last()
        .map(|point| point.unrealized_pnl)
        .unwrap_or(0.0);
    let total_pnl = realized_pnl + unrealized_pnl;
    let win_rate = if trades.is_empty() {
        0.0
    } else {
        winning_trades as f64 / trades.len() as f64
    };

    let mut peak: f64 = 0.0;
    let mut max_drawdown: f64 = 0.0;
    for point in equity_curve {
        peak = peak.max(point.equity);
        max_drawdown = max_drawdown.max(peak - point.equity);
    }

    BacktestStats {
        total_trades: trades.len(),
        winning_trades,
        losing_trades,
        open_positions: open_positions.len(),
        win_rate,
        realized_pnl,
        unrealized_pnl,
        total_pnl,
        average_trade_return_pct,
        max_drawdown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indicators::{ema_for, sma_for};
    use crate::market::{Bar, InMemoryDataSource, PriceSeries};

    #[test]
    fn initializes_and_runs_cross_asset_strategy() {
        let mut source = InMemoryDataSource::new();
        source.insert(series(
            "AAPL",
            TimeFrame::Daily,
            &[12.0, 12.0, 7.0, 6.0, 5.0],
        ));
        source.insert(series(
            "GOOGL",
            TimeFrame::Hourly,
            &[10.0, 10.0, 10.0, 10.0, 10.0],
        ));

        let buy_logic = sma_for(2, TimeFrame::Daily, "AAPL").crosses_below(ema_for(
            2,
            TimeFrame::Hourly,
            "GOOGL",
        ));
        let sell_logic = sma_for(2, TimeFrame::Daily, "AAPL").less_than(7.0);
        let mut strategy = Strategy::new(vec!["AAPL"], buy_logic, sell_logic);

        strategy.initialize(&source).unwrap();
        let report = strategy.run().unwrap();

        assert_eq!(report.trades.len(), 1);
        assert_eq!(report.trades[0].asset, Asset::new("AAPL"));
        assert_eq!(report.trades[0].entry_time, 3);
        assert_eq!(report.trades[0].exit_time, 4);
        assert_eq!(report.stats.total_trades, 1);
        assert_eq!(report.stats.open_positions, 0);
        assert!(!report.candles.is_empty());
        assert!(!report.indicators.is_empty());
        assert!(!report.equity_curve.is_empty());
        assert_eq!(report.logs.len(), 2);
    }

    fn series(symbol: &str, timeframe: TimeFrame, closes: &[f64]) -> PriceSeries {
        PriceSeries::new(
            Asset::new(symbol),
            timeframe,
            closes
                .iter()
                .enumerate()
                .map(|(index, close)| {
                    Bar::new(index as i64 + 1, *close, *close, *close, *close, 100.0)
                })
                .collect(),
        )
    }
}

use std::collections::{BTreeMap, BTreeSet, HashMap};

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
    starting_capital: f64,
    position_sizing: PositionSizing,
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
            starting_capital: 100_000.0,
            position_sizing: PositionSizing::FixedQuantity(1.0),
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

    /// Sets the starting account capital used by the backtest.
    pub fn with_starting_capital(mut self, starting_capital: f64) -> Self {
        self.starting_capital = starting_capital.max(0.0);
        self
    }

    /// Sets the position sizing model used for new entries.
    pub fn with_position_sizing(mut self, position_sizing: PositionSizing) -> Self {
        self.position_sizing = position_sizing;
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
        let mut equity_curve = Vec::new();
        let mut account_equity_curve = Vec::new();
        let mut open_positions = HashMap::<String, OpenPosition>::new();
        let mut cash_balance = self.starting_capital;
        let mut realized_pnl = 0.0;

        let asset_timestamps = self
            .targets
            .iter()
            .map(|asset| {
                data.timestamps(asset, self.primary_timeframe)
                    .map(|timestamps| (asset.symbol().to_string(), timestamps))
            })
            .collect::<Result<BTreeMap<_, _>, _>>()?;
        let mut all_timestamps = BTreeSet::new();
        for timestamps in asset_timestamps.values() {
            all_timestamps.extend(timestamps.iter().copied());
        }

        for timestamp in all_timestamps {
            let active_assets = self
                .targets
                .iter()
                .filter(|asset| {
                    asset_timestamps
                        .get(asset.symbol())
                        .is_some_and(|timestamps| timestamps.contains(&timestamp))
                })
                .cloned()
                .collect::<Vec<_>>();

            for asset in &active_assets {
                if let Some(open) = open_positions.get(asset.symbol()).cloned() {
                    let ctx = EvaluationContext::new(asset, timestamp, data);
                    if self.sell_logic.evaluate(&ctx)? {
                        let exit_price =
                            data.close_at_or_before(asset, self.primary_timeframe, timestamp)?;
                        let proceeds = exit_price * open.quantity;
                        let trade_realized_pnl = (exit_price - open.entry_price) * open.quantity;
                        realized_pnl += trade_realized_pnl;
                        cash_balance += proceeds;
                        trades.push(Trade {
                            asset: asset.clone(),
                            entry_time: open.entry_time,
                            exit_time: timestamp,
                            entry_price: open.entry_price,
                            exit_price,
                            quantity: open.quantity,
                            cost_basis: open.cost_basis,
                            proceeds,
                            realized_pnl: trade_realized_pnl,
                            return_pct: (exit_price - open.entry_price) / open.entry_price,
                        });
                        logs.push(BacktestLog {
                            timestamp,
                            asset: Some(asset.clone()),
                            event: BacktestLogEvent::Sell,
                            message: format!(
                                "exited long {} qty {} at {}",
                                asset.symbol(),
                                open.quantity,
                                exit_price
                            ),
                        });
                        open_positions.remove(asset.symbol());
                    }
                }
            }

            for asset in &active_assets {
                if open_positions.contains_key(asset.symbol()) {
                    continue;
                }

                let ctx = EvaluationContext::new(asset, timestamp, data);
                if self.buy_logic.evaluate(&ctx)? {
                    let entry_price =
                        data.close_at_or_before(asset, self.primary_timeframe, timestamp)?;
                    let quantity = self.position_sizing.quantity(cash_balance, entry_price);
                    let cost_basis = quantity * entry_price;

                    if quantity <= 0.0 || cost_basis <= 0.0 {
                        logs.push(BacktestLog {
                            timestamp,
                            asset: Some(asset.clone()),
                            event: BacktestLogEvent::SkippedBuy,
                            message: format!(
                                "skipped long {} because computed quantity was non-positive",
                                asset.symbol()
                            ),
                        });
                        continue;
                    }

                    if cost_basis > cash_balance {
                        logs.push(BacktestLog {
                            timestamp,
                            asset: Some(asset.clone()),
                            event: BacktestLogEvent::SkippedBuy,
                            message: format!(
                                "skipped long {} because cost {} exceeded cash balance {}",
                                asset.symbol(),
                                cost_basis,
                                cash_balance
                            ),
                        });
                        continue;
                    }

                    cash_balance -= cost_basis;
                    open_positions.insert(
                        asset.symbol().to_string(),
                        OpenPosition {
                            asset: asset.clone(),
                            entry_time: timestamp,
                            entry_price,
                            quantity,
                            cost_basis,
                        },
                    );
                    logs.push(BacktestLog {
                        timestamp,
                        asset: Some(asset.clone()),
                        event: BacktestLogEvent::Buy,
                        message: format!(
                            "entered long {} qty {} at {}",
                            asset.symbol(),
                            quantity,
                            entry_price
                        ),
                    });
                }
            }

            let market_value = open_positions
                .values()
                .map(|position| {
                    data.close_at_or_before(&position.asset, self.primary_timeframe, timestamp)
                        .map(|close| close * position.quantity)
                })
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .sum::<f64>();
            let unrealized_pnl = open_positions
                .values()
                .map(|position| {
                    data.close_at_or_before(&position.asset, self.primary_timeframe, timestamp)
                        .map(|close| (close - position.entry_price) * position.quantity)
                })
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .sum::<f64>();

            equity_curve.push(EquityPoint {
                timestamp,
                equity: realized_pnl + unrealized_pnl,
                realized_pnl,
                unrealized_pnl,
                open_positions: open_positions.len(),
            });
            account_equity_curve.push(AccountEquityPoint {
                timestamp,
                cash_balance,
                market_value,
                account_equity: cash_balance + market_value,
                realized_pnl,
                unrealized_pnl,
                open_positions: open_positions.len(),
            });
        }

        let open_positions = open_positions.into_values().collect::<Vec<_>>();
        for open in &open_positions {
            logs.push(BacktestLog {
                timestamp: open.entry_time,
                asset: Some(open.asset.clone()),
                event: BacktestLogEvent::OpenPosition,
                message: format!(
                    "carried open long {} qty {} from {} at {}",
                    open.asset.symbol(),
                    open.quantity,
                    open.entry_time,
                    open.entry_price
                ),
            });
        }

        let stats = build_stats(
            self.starting_capital,
            cash_balance,
            &equity_curve,
            &account_equity_curve,
            &trades,
            &open_positions,
        );

        Ok(BacktestReport {
            equity_curve,
            account_equity_curve,
            trades,
            candles: data.candle_series(),
            indicators: data.indicator_series(),
            cash_balance,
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
    pub quantity: f64,
    pub cost_basis: f64,
    pub proceeds: f64,
    pub realized_pnl: f64,
    pub return_pct: f64,
}

/// One still-open long position at the end of a backtest.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenPosition {
    pub asset: Asset,
    pub entry_time: i64,
    pub entry_price: f64,
    pub quantity: f64,
    pub cost_basis: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PositionSizing {
    FixedQuantity(f64),
    FixedNotional(f64),
    PercentOfCash(f64),
}

impl PositionSizing {
    fn quantity(self, cash_balance: f64, entry_price: f64) -> f64 {
        if entry_price <= 0.0 {
            return 0.0;
        }

        match self {
            Self::FixedQuantity(quantity) => quantity.max(0.0),
            Self::FixedNotional(notional) => (notional.max(0.0) / entry_price).max(0.0),
            Self::PercentOfCash(percent) => {
                let fraction = percent.clamp(0.0, 1.0);
                ((cash_balance * fraction) / entry_price).max(0.0)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EquityPoint {
    pub timestamp: i64,
    pub equity: f64,
    pub realized_pnl: f64,
    pub unrealized_pnl: f64,
    pub open_positions: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AccountEquityPoint {
    pub timestamp: i64,
    pub cash_balance: f64,
    pub market_value: f64,
    pub account_equity: f64,
    pub realized_pnl: f64,
    pub unrealized_pnl: f64,
    pub open_positions: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BacktestLogEvent {
    Buy,
    Sell,
    OpenPosition,
    SkippedBuy,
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
    pub starting_capital: f64,
    pub ending_cash_balance: f64,
    pub ending_account_equity: f64,
    pub return_pct: f64,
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
            starting_capital: 0.0,
            ending_cash_balance: 0.0,
            ending_account_equity: 0.0,
            return_pct: 0.0,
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
    pub account_equity_curve: Vec<AccountEquityPoint>,
    pub trades: Vec<Trade>,
    pub candles: Vec<PreparedCandleSeries>,
    pub indicators: Vec<PreparedIndicatorSeries>,
    pub cash_balance: f64,
    pub stats: BacktestStats,
    pub logs: Vec<BacktestLog>,
}

fn build_stats(
    starting_capital: f64,
    ending_cash_balance: f64,
    equity_curve: &[EquityPoint],
    account_equity_curve: &[AccountEquityPoint],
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
    let realized_pnl = trades.iter().map(|trade| trade.realized_pnl).sum::<f64>();
    let unrealized_pnl = equity_curve
        .last()
        .map(|point| point.unrealized_pnl)
        .unwrap_or(0.0);
    let total_pnl = realized_pnl + unrealized_pnl;
    let ending_account_equity = account_equity_curve
        .last()
        .map(|point| point.account_equity)
        .unwrap_or(starting_capital);
    let return_pct = if starting_capital > 0.0 {
        (ending_account_equity - starting_capital) / starting_capital
    } else {
        0.0
    };
    let win_rate = if trades.is_empty() {
        0.0
    } else {
        winning_trades as f64 / trades.len() as f64
    };

    let mut peak: f64 = starting_capital;
    let mut max_drawdown: f64 = 0.0;
    for point in account_equity_curve {
        peak = peak.max(point.account_equity);
        max_drawdown = max_drawdown.max(peak - point.account_equity);
    }

    BacktestStats {
        starting_capital,
        ending_cash_balance,
        ending_account_equity,
        return_pct,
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

use std::collections::HashMap;

use crate::indicators::{EvaluationContext, SignalRule, prepare_data};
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
                        position = None;
                    }
                    _ => {}
                }
            }

            if let Some(open) = position {
                open_positions.insert(asset.symbol().to_string(), open);
            }
        }

        Ok(BacktestReport {
            trades,
            open_positions,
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

/// Backtest output containing closed trades and remaining open positions.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BacktestReport {
    pub trades: Vec<Trade>,
    pub open_positions: HashMap<String, OpenPosition>,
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

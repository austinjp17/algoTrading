use crate::indicators::{EvaluationContext, SignalRule, prepare_data};
use crate::market::{Asset, AssetUniverse, MarketDataError, MarketDataSource};

/// Builds a screener from an asset universe and reusable signal rule.
pub fn screen(assets: impl Into<AssetUniverse>, rule: SignalRule) -> Screener {
    Screener::new(assets, rule)
}

/// Evaluates a signal rule against the latest available data for each target asset.
#[derive(Debug, Clone)]
pub struct Screener {
    assets: Vec<Asset>,
    rule: SignalRule,
}

impl Screener {
    /// Creates a screener from an asset universe and rule.
    pub fn new(assets: impl Into<AssetUniverse>, rule: SignalRule) -> Self {
        Self {
            assets: assets.into().into_assets(),
            rule,
        }
    }

    /// Runs the screen and returns assets whose rule evaluates to true.
    pub fn run<S>(&self, source: &S) -> Result<Vec<Asset>, MarketDataError>
    where
        S: MarketDataSource + ?Sized,
    {
        let data = prepare_data(source, &self.assets, &[&self.rule], &[])?;
        let mut matches = Vec::new();

        for asset in &self.assets {
            let mut indicators = Vec::new();
            self.rule.collect_indicators(&mut indicators);
            let timeframes = indicators
                .iter()
                .map(|indicator| indicator.timeframe())
                .collect::<Vec<_>>();

            if let Some(timestamp) = data.latest_timestamp(asset, &timeframes) {
                let ctx = EvaluationContext::new(asset, timestamp, &data);
                if self.rule.evaluate(&ctx)? {
                    matches.push(asset.clone());
                }
            }
        }

        Ok(matches)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indicators::{rsi, sma};
    use crate::market::{Bar, InMemoryDataSource, PriceSeries, TimeFrame};

    #[test]
    fn screens_assets_with_shared_indicator_rule() {
        let mut source = InMemoryDataSource::new();
        source.insert(series("AAA", TimeFrame::Daily, &[1.0, 2.0, 3.0, 4.0, 5.0]));
        source.insert(series("AAA", TimeFrame::Hourly, &[1.0, 1.0, 1.0, 1.0, 1.0]));
        source.insert(series("BBB", TimeFrame::Daily, &[5.0, 4.0, 3.0, 2.0, 1.0]));
        source.insert(series("BBB", TimeFrame::Hourly, &[5.0, 4.0, 3.0, 2.0, 1.0]));

        let rule = sma(3, TimeFrame::Daily)
            .greater_than(sma(2, TimeFrame::Hourly))
            .and(rsi(2, TimeFrame::Daily).greater_than(70.0));
        let targets = screen(vec!["AAA", "BBB"], rule).run(&source).unwrap();

        assert_eq!(targets, vec![Asset::new("AAA")]);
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

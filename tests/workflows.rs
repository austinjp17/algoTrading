use backtesting_v6::backtesting::Strategy;
use backtesting_v6::indicators::{close, ema_for, sma, sma_for};
use backtesting_v6::market::{
    Asset, AssetUniverse, Bar, InMemoryDataSource, PriceSeries, TimeFrame,
};
use backtesting_v6::screening::screen;

#[test]
fn screener_filters_a_public_asset_universe() {
    let mut source = InMemoryDataSource::new();
    source.insert(series(
        "AAPL",
        TimeFrame::Daily,
        &[10.0, 11.0, 12.0, 13.0, 14.0],
    ));
    source.insert(series(
        "MSFT",
        TimeFrame::Daily,
        &[14.0, 13.0, 12.0, 11.0, 10.0],
    ));

    let universe = AssetUniverse::from_symbols(["AAPL", "MSFT"]).take(2);
    let rule = close(TimeFrame::Daily).greater_than(sma(3, TimeFrame::Daily));

    let matches = screen(universe, rule).run(&source).unwrap();

    assert_eq!(matches, vec![Asset::new("AAPL")]);
}

#[test]
fn strategy_requires_initialize_before_run() {
    let buy_logic = close(TimeFrame::Daily).greater_than(10.0);
    let sell_logic = close(TimeFrame::Daily).less_than(9.0);
    let strategy = Strategy::new(vec!["AAPL"], buy_logic, sell_logic);

    let error = strategy
        .run()
        .expect_err("strategy should reject run before initialize");

    assert_eq!(error.to_string(), "strategy must be initialized");
}

#[test]
fn strategy_keeps_open_position_when_no_sell_signal_occurs() {
    let mut source = InMemoryDataSource::new();
    source.insert(series(
        "AAPL",
        TimeFrame::Daily,
        &[12.0, 12.0, 7.0, 6.0, 5.0, 5.0],
    ));
    source.insert(series(
        "GOOGL",
        TimeFrame::Hourly,
        &[10.0, 10.0, 10.0, 10.0, 10.0, 10.0],
    ));

    let buy_logic =
        sma_for(2, TimeFrame::Daily, "AAPL").crosses_below(ema_for(2, TimeFrame::Hourly, "GOOGL"));
    let sell_logic = close(TimeFrame::Daily).greater_than(100.0);

    let mut strategy = Strategy::new(vec!["AAPL"], buy_logic, sell_logic);
    strategy.initialize(&source).unwrap();

    let report = strategy.run().unwrap();

    assert!(report.trades.is_empty());
    assert_eq!(report.stats.open_positions, 1);
    assert_eq!(report.candles.len(), 2);
    assert!(!report.indicators.is_empty());
    assert!(!report.equity_curve.is_empty());
    assert!(
        report
            .logs
            .iter()
            .any(|log| log.message.contains("carried open long AAPL"))
    );
}

fn series(symbol: &str, timeframe: TimeFrame, closes: &[f64]) -> PriceSeries {
    PriceSeries::new(
        Asset::new(symbol),
        timeframe,
        closes
            .iter()
            .enumerate()
            .map(|(index, close)| Bar::new(index as i64 + 1, *close, *close, *close, *close, 100.0))
            .collect(),
    )
}

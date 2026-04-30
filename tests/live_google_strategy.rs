use backtesting_v6::backtesting::Strategy;
use backtesting_v6::data_layer::AlphaVantageLiveDataSource;
use backtesting_v6::indicators::{close, sma};
use backtesting_v6::market::TimeFrame;

#[test]
#[ignore = "uses live Alpha Vantage market data and network access"]
fn runs_google_daily_sma_cross_strategy_over_latest_hundred_days() {
    let source =
        AlphaVantageLiveDataSource::from_env().expect("expected Alpha Vantage API key in env");

    let buy_logic = close(TimeFrame::Daily).crosses_above(sma(20, TimeFrame::Daily));
    let sell_logic = close(TimeFrame::Daily).crosses_below(sma(20, TimeFrame::Daily));

    let mut strategy = Strategy::new(vec!["GOOGL"], buy_logic, sell_logic)
        .with_primary_timeframe(TimeFrame::Daily)
        .with_history_bars(100);

    strategy
        .initialize(&source)
        .expect("live daily Google strategy should initialize");
    let report = strategy
        .run()
        .expect("live daily Google strategy should run");

    assert!(
        report
            .trades
            .iter()
            .all(|trade| trade.asset.symbol() == "GOOGL")
    );
    assert!(
        report
            .candles
            .iter()
            .all(|series| series.asset.symbol() == "GOOGL")
    );
    assert!(
        report
            .indicators
            .iter()
            .all(|indicator| indicator.asset.symbol() == "GOOGL")
    );

    println!(
        "GOOGL daily 20 SMA cross over latest 100 days: {} closed trades, {} open positions",
        report.trades.len(),
        report.stats.open_positions
    );
}

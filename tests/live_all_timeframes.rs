use backtesting_v6::data_layer::AlphaVantageLiveDataSource;
use backtesting_v6::market::{Asset, MarketDataSource, TimeFrame};

#[test]
#[ignore = "uses live Alpha Vantage network access"]
fn fetches_daily_weekly_and_monthly_timeframes() {
    let source =
        AlphaVantageLiveDataSource::from_env().expect("expected Alpha Vantage API key in env");
    let asset = Asset::new("GOOGL");

    for timeframe in [TimeFrame::Daily, TimeFrame::Weekly, TimeFrame::Monthly] {
        let series = source
            .load_price_history(&asset, timeframe, 5)
            .unwrap_or_else(|error| panic!("failed to fetch {timeframe:?}: {error}"));

        assert_eq!(series.asset().symbol(), "GOOGL");
        assert_eq!(series.timeframe(), timeframe);
        assert!(!series.bars().is_empty(), "expected bars for {timeframe:?}");
        assert!(series.bars().len() <= 5);
    }
}

#[test]
#[ignore = "uses live Alpha Vantage intraday endpoints and may require premium access"]
fn fetches_all_intraday_timeframes() {
    let source =
        AlphaVantageLiveDataSource::from_env().expect("expected Alpha Vantage API key in env");
    let asset = Asset::new("GOOGL");
    let timeframes = [
        TimeFrame::Minutes(1),
        TimeFrame::Minutes(5),
        TimeFrame::Minutes(15),
        TimeFrame::Minutes(30),
        TimeFrame::Minutes(60),
        TimeFrame::Hourly,
    ];

    for timeframe in timeframes {
        let series = source
            .load_price_history(&asset, timeframe, 5)
            .unwrap_or_else(|error| panic!("failed to fetch {timeframe:?}: {error}"));

        assert_eq!(series.asset().symbol(), "GOOGL");
        assert_eq!(series.timeframe(), timeframe);
        assert!(!series.bars().is_empty(), "expected bars for {timeframe:?}");
        assert!(series.bars().len() <= 5);
    }
}

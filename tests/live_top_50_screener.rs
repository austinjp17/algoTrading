use std::fs;
use std::path::Path;

use backtesting_v6::data_layer::AlphaVantageLiveDataSource;
use backtesting_v6::indicators::{close, sma};
use backtesting_v6::market::{Asset, AssetUniverse, TimeFrame};
use backtesting_v6::screening::screen;

#[test]
#[ignore = "uses live Alpha Vantage market data and network access"]
fn screens_top_five_companies_above_twenty_day_sma() {
    let symbols = top_five_symbols_from_csv("ticker_cats/tickers/top_50.csv");
    let universe = AssetUniverse::from_symbols(symbols.clone());
    let source =
        AlphaVantageLiveDataSource::from_env().expect("expected Alpha Vantage API key in env");

    let rule = close(TimeFrame::Daily).greater_than(sma(20, TimeFrame::Daily));
    let matches = screen(universe, rule)
        .run(&source)
        .expect("live screener should complete successfully");

    for asset in &matches {
        assert!(
            symbols.iter().any(|symbol| symbol == asset.symbol()),
            "screen returned unexpected symbol {}",
            asset.symbol()
        );
    }

    let matched_symbols = matches
        .iter()
        .map(|asset| asset.symbol().to_string())
        .collect::<Vec<_>>();
    println!("Top 5 symbols above 20-day SMA: {:?}", matched_symbols);
}

fn top_five_symbols_from_csv(path: &str) -> Vec<String> {
    let csv = fs::read_to_string(Path::new(path)).expect("ticker csv should be readable");
    csv.lines()
        .skip(1)
        .filter_map(|line| line.split(',').next())
        .take(5)
        .map(|symbol| Asset::new(symbol).symbol().to_string())
        .collect()
}

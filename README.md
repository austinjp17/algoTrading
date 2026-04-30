# backtesting_v6

Rust market screening and backtesting primitives built around a shared indicator model and Alpha Vantage data access.

## Current Modules

- `data_layer`: Alpha Vantage endpoint builders plus a live Alpha Vantage `MarketDataSource`
- `market`: shared asset, bar, timeframe, and price-series objects
- `indicators`: indicator definitions and boolean rule composition
- `screening`: screener execution over an asset universe
- `backtesting`: long-only strategy initialization and execution

## Setup

### Requirements

- Rust toolchain
- An Alpha Vantage API key for live tests and live market fetching

### Environment

The crate looks for either of these environment variables:

```bash
export ALPHAVANTAGE_API_KEY="your_key_here"
```

or

```bash
export ALPHA_VANTAGE_API_KEY="your_key_here"
```

Optional live-request rate-limit overrides:

```bash
export CPM="20"
export CPS="5"
```

Defaults:

- `CPM`: `20`
- `CPS`: `5`

## Install And Build

```bash
cargo build
```

Run the normal test suite:

```bash
cargo test
```

The live Alpha Vantage tests are ignored by default because they use network access and live market data.

## Architecture

The main design choice is that the screener and backtester share the same:

- `Asset`
- `TimeFrame`
- `PriceSeries`
- indicator objects like `sma`, `ema`, `rsi`, `close`
- boolean rule objects like `greater_than`, `crosses_above`, `crosses_below`

That means the same indicator expressions can be reused across:

1. universe screening
2. strategy entry logic
3. strategy exit logic

## Alpha Vantage Data Layer

`AlphaVantageClient` builds documented Alpha Vantage endpoints without executing them.

Example:

```rust
use backtesting_v6::data_layer::{AlphaVantageClient, DataType, TimeSeriesOptions};

let client = AlphaVantageClient::from_env()?;
let endpoint = client.time_series_daily(
    "GOOGL",
    TimeSeriesOptions {
        output_size: None,
        datatype: Some(DataType::Csv),
    },
);

println!("{}", endpoint.url());
# Ok::<(), Box<dyn std::error::Error>>(())
```

`AlphaVantageLiveDataSource` is the live fetcher currently implemented in the crate.

Current live support:

- intraday equity bars for `1min`, `5min`, `15min`, `30min`, and `60min`
- `Hourly` mapped to Alpha Vantage `60min` intraday bars
- daily equity bars
- weekly equity bars
- monthly equity bars
- CSV response parsing
- `outputsize=compact` for the latest 100 daily data points
- `outputsize=compact` or `full` for intraday bars depending on requested lookback
- in-process rate limiting at `20` calls per minute and `5` calls per second by default

## Market Objects

Example:

```rust
use backtesting_v6::market::{AssetUniverse, TimeFrame};

let symbols = AssetUniverse::from_symbols(["NVDA", "GOOGL", "AAPL"]).take(3);
let timeframe = TimeFrame::Daily;
```

## Indicator Examples

Indicators default to the current target asset:

```rust
use backtesting_v6::indicators::{close, rsi, sma};
use backtesting_v6::market::TimeFrame;

let rule = close(TimeFrame::Daily)
    .greater_than(sma(20, TimeFrame::Daily))
    .and(rsi(14, TimeFrame::Daily).greater_than(60.0));
```

Indicators can also be pinned to a specific symbol for cross-asset logic:

```rust
use backtesting_v6::indicators::{ema_for, sma_for};
use backtesting_v6::market::TimeFrame;

let rule = sma_for(20, TimeFrame::Daily, "AAPL")
    .greater_than(ema_for(10, TimeFrame::Daily, "MSFT"));
```

## Screener Example

```rust
use backtesting_v6::indicators::{close, sma};
use backtesting_v6::market::{AssetUniverse, TimeFrame};
use backtesting_v6::screening::screen;

let universe = AssetUniverse::from_symbols(["NVDA", "GOOGL", "AAPL"]);
let rule = close(TimeFrame::Daily).greater_than(sma(20, TimeFrame::Daily));

// source must implement MarketDataSource
// let results = screen(universe, rule).run(&source)?;
```

Live test already in the repo:

```bash
cargo test --test live_top_50_screener -- --ignored --nocapture
```

That test:

- reads the first 5 symbols from `ticker_cats/tickers/top_50.csv`
- fetches live daily data from Alpha Vantage
- returns the symbols trading above their 20-day SMA

## Backtesting Example

```rust
use backtesting_v6::backtesting::{PositionSizing, Strategy};
use backtesting_v6::indicators::{close, sma};
use backtesting_v6::market::TimeFrame;

let buy_logic = close(TimeFrame::Daily).crosses_above(sma(20, TimeFrame::Daily));
let sell_logic = close(TimeFrame::Daily).crosses_below(sma(20, TimeFrame::Daily));

let mut strategy = Strategy::new(vec!["GOOGL"], buy_logic, sell_logic)
    .with_starting_capital(100_000.0)
    .with_position_sizing(PositionSizing::PercentOfCash(0.10))
    .with_primary_timeframe(TimeFrame::Daily)
    .with_history_bars(100);

// strategy.initialize(&source)?;
// let report = strategy.run()?;
//
// report.equity_curve
// report.account_equity_curve
// report.trades
// report.candles
// report.indicators
// report.cash_balance
// report.stats
// report.logs
```

`BacktestReport` now returns:

- `equity_curve`: PnL-only curve over the backtest timeline
- `account_equity_curve`: true account-equity curve with cash balance and marked-to-market open positions
- `trades`: closed trades
- `candles`: underlying price series used by the backtest
- `indicators`: precomputed indicator value vectors used by the rules
- `cash_balance`: ending cash balance
- `stats`: summary metrics such as trade counts, win rate, PnL, and drawdown
- `logs`: buy, sell, skipped-buy, and carried-open-position events

Strategy configuration now includes:

- starting capital
- position sizing
- primary timeframe
- requested history bars

Live daily strategy test already in the repo:

```bash
cargo test --test live_google_strategy -- --ignored --nocapture
```

That test:

- fetches `GOOGL` daily data from Alpha Vantage
- uses the latest 100 daily bars
- buys when price crosses above the 20-day SMA
- sells when price crosses back below the 20-day SMA

Live timeframe coverage tests already in the repo:

```bash
cargo test --test live_all_timeframes -- --ignored --nocapture
```

Those tests cover:

- `Daily`
- `Weekly`
- `Monthly`
- `Minutes(1)`
- `Minutes(5)`
- `Minutes(15)`
- `Minutes(30)`
- `Minutes(60)`
- `Hourly`

## Notes On Live Tests

- Alpha Vantage rate limits still apply
- the live client enforces its own throttle using `CPM` and `CPS`, defaulting to `20/min` and `5/sec`
- live results will change over time
- ignored tests are intended to be run on demand
- if the API key is not set, env-backed tests fall back cleanly in the standard suite
- Alpha Vantage currently documents `TIME_SERIES_INTRADAY` as a premium endpoint, so the intraday live test may require a premium plan

## Useful Commands

Format:

```bash
cargo fmt
```

Run all non-ignored tests:

```bash
cargo test
```

Compile tests without running:

```bash
cargo test --no-run
```

Run the live top-5 screener:

```bash
cargo test --test live_top_50_screener -- --ignored --nocapture
```

Run the live Google daily strategy:

```bash
cargo test --test live_google_strategy -- --ignored --nocapture
```

Run the live all-timeframes fetch tests:

```bash
cargo test --test live_all_timeframes -- --ignored --nocapture
```

Debug unexpected Alpha Vantage responses during live tests:

```bash
ALPHAVANTAGE_DEBUG=1 cargo test --test live_all_timeframes -- --ignored --nocapture
```

## Limitations

Current limitations in the codebase:

- backtesting is currently long-only
- there is no portfolio sizing or cash management layer yet
- there is no order book, slippage, fee, or fill model yet
- the live data parser is intentionally narrow and only covers the equity CSV formats in use now

## Relevant Files

- [src/data_layer.rs](src/data_layer.rs)
- [src/market.rs](src/market.rs)
- [src/indicators.rs](src/indicators.rs)
- [src/screening.rs](src/screening.rs)
- [src/backtesting.rs](src/backtesting.rs)
- [tests/live_top_50_screener.rs](tests/live_top_50_screener.rs)
- [tests/live_google_strategy.rs](tests/live_google_strategy.rs)
- [tests/live_all_timeframes.rs](tests/live_all_timeframes.rs)

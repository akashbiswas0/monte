//! `Midpoint` signal.
//!
//! Parameters:
//! - `instrument`: feed instrument to observe.
//! - `exclude_own_orders` (default `false`): price the book without this
//!   strategy's own resting orders, as `Microprice` does.
//!
//! Behavior:
//! - Subscribes to book updates for `instrument`.
//! - On each subscribed book update, reads the feed best bid and best ask.
//! - Emits `(best_bid_price + best_ask_price) / 2` when both prices are positive
//!   and the bid is not greater than the ask.
//! - With `exclude_own_orders`, the best prices are the best ones holding
//!   someone else's quantity, so our own quote at the top of a side does not
//!   move the midpoint. Also recomputes when only our orders change.
//! - Becomes invalid when either side of the book is missing or crossed.

use monte_config::SignalConfig;
use monte_core::{InstrumentId, Side, SignalId};
use monte_feed::{Feed, FeedBookUpdate, FeedMultiLevelBookUpdate};

use crate::own_orders::{
    KEPT_LEVELS, KeptLevel, OwnRestingOrders, keep_levels, levels_without_own,
};
use crate::{
    BuildError, MutableSignalState, Signal, SignalContext, SignalUpdate, SignalValue,
    optional_bool_param, required_id, required_string_param,
};

#[derive(Clone, Debug)]
struct MidpointSignal {
    id: SignalId,
    instrument: InstrumentId,
    book_update_subscriptions: Vec<InstrumentId>,
    own_resting_order_subscriptions: Vec<InstrumentId>,
    /// The book's best levels at the last book update, kept only with
    /// `exclude_own_orders`.
    bids: Vec<KeptLevel>,
    asks: Vec<KeptLevel>,
    value: SignalValue,
    is_valid: bool,
    dependencies: Vec<SignalId>,
}

impl Signal for MidpointSignal {
    fn id(&self) -> &SignalId {
        &self.id
    }

    fn dependencies(&self) -> &[SignalId] {
        &self.dependencies
    }

    fn book_update_subscriptions(&self) -> &[InstrumentId] {
        &self.book_update_subscriptions
    }

    fn own_resting_order_subscriptions(&self) -> &[InstrumentId] {
        &self.own_resting_order_subscriptions
    }

    fn on_book_update(&mut self, ctx: &SignalContext, event: &FeedBookUpdate) -> SignalUpdate {
        self.update_from_book(ctx, event.feed)
    }

    fn on_multi_level_book_update(
        &mut self,
        ctx: &SignalContext,
        event: &FeedMultiLevelBookUpdate,
    ) -> SignalUpdate {
        self.update_from_book(ctx, event.feed)
    }

    fn on_own_resting_orders_update(
        &mut self,
        ctx: &SignalContext,
        _instrument: &InstrumentId,
    ) -> SignalUpdate {
        let next = self.from_kept_levels(ctx.own_resting_orders(&self.instrument));
        self.set_number_and_validity(next)
    }

    fn value(&self) -> SignalValue {
        self.value.clone()
    }

    fn is_valid(&self) -> bool {
        self.is_valid
    }
}

impl MidpointSignal {
    fn update_from_book(&mut self, ctx: &SignalContext, feed: &Feed) -> SignalUpdate {
        let next = if self.own_resting_order_subscriptions.is_empty() {
            midpoint(
                feed.best_bid().map(|level| level.price),
                feed.best_ask().map(|level| level.price),
            )
        } else {
            keep_levels(&mut self.bids, feed.buy_book().levels(), KEPT_LEVELS);
            keep_levels(&mut self.asks, feed.sell_book().levels(), KEPT_LEVELS);
            self.from_kept_levels(ctx.own_resting_orders(&self.instrument))
        };
        self.set_number_and_validity(next)
    }

    fn from_kept_levels(&self, own: Option<&OwnRestingOrders>) -> Option<f64> {
        let best = |levels, side| levels_without_own(levels, side, own).next();
        midpoint(
            best(&self.bids, Side::Buy).map(|level| level.price),
            best(&self.asks, Side::Sell).map(|level| level.price),
        )
    }
}

fn midpoint(bid: Option<f64>, ask: Option<f64>) -> Option<f64> {
    let (bid, ask) = (bid?, ask?);
    (bid > 0.0 && ask > 0.0 && bid <= ask).then_some((bid + ask) / 2.0)
}

impl MutableSignalState for MidpointSignal {
    fn value_mut(&mut self) -> &mut SignalValue {
        &mut self.value
    }

    fn valid_mut(&mut self) -> &mut bool {
        &mut self.is_valid
    }
}

pub(crate) fn build_midpoint_signal(config: &SignalConfig) -> Result<Box<dyn Signal>, BuildError> {
    let instrument: InstrumentId = required_string_param(config, "instrument")?.into();
    let exclude_own_orders = optional_bool_param(config, "exclude_own_orders", false)?;
    Ok(Box::new(MidpointSignal {
        id: required_id(config)?,
        book_update_subscriptions: vec![instrument.clone()],
        own_resting_order_subscriptions: if exclude_own_orders {
            vec![instrument.clone()]
        } else {
            Vec::new()
        },
        instrument,
        bids: Vec::new(),
        asks: Vec::new(),
        value: SignalValue::default(),
        is_valid: false,
        dependencies: Vec::new(),
    }))
}

#[cfg(test)]
mod tests {
    use crate::test_support::{apply_book_from_levels, assert_notification, signal_config};
    use crate::{OwnRestingOrders, SignalGraph, SignalId, SignalRegistry, SignalValue};
    use monte_core::{InstrumentId, Side};
    use serde_json::json;

    const ID: &str = "Midpoint:test";
    const EXCLUDING: &str = "Midpoint:excluding";

    fn graph() -> SignalGraph {
        let instrument = ("instrument", json!("EX.A"));
        SignalGraph::from_configs(
            &[
                signal_config(ID, "Midpoint", vec![instrument.clone()]),
                signal_config(
                    EXCLUDING,
                    "Midpoint",
                    vec![instrument, ("exclude_own_orders", json!(true))],
                ),
            ],
            &SignalRegistry::with_builtins(),
        )
        .expect("graph builds")
    }

    fn value(graph: &SignalGraph, id: &str) -> Option<f64> {
        let id = SignalId::from(id);
        graph.is_valid(&id).then(|| match graph.signal_value(&id) {
            Some(SignalValue::Number(value)) => value,
            other => panic!("expected a number, got {other:?}"),
        })
    }

    #[test]
    fn our_own_quote_moves_only_the_midpoint_that_keeps_it() {
        let mut graph = graph();
        let instrument = InstrumentId::from("EX.A");
        let asks = vec![(102.0, 2.0), (103.0, 5.0)];
        apply_book_from_levels(&mut graph, "EX.A", vec![(99.0, 6.0)], asks.clone());
        assert_eq!(value(&graph, ID), Some(100.5));
        assert_eq!(value(&graph, EXCLUDING), Some(100.5));

        // We join above the best bid, alone.
        let ours = || OwnRestingOrders::from_orders([(Side::Buy, 100.0, 4.0)]);
        graph.set_own_resting_orders(&instrument, ours());
        apply_book_from_levels(
            &mut graph,
            "EX.A",
            vec![(100.0, 4.0), (99.0, 6.0)],
            asks.clone(),
        );
        assert_eq!(value(&graph, ID), Some(101.0));
        assert_eq!(value(&graph, EXCLUDING), Some(100.5));

        // Someone else joins our level, so it is a real best bid.
        apply_book_from_levels(&mut graph, "EX.A", vec![(100.0, 5.0), (99.0, 6.0)], asks);
        assert_eq!(value(&graph, EXCLUDING), Some(101.0));
    }

    #[test]
    fn recomputes_when_only_our_orders_change() {
        let mut graph = graph();
        let instrument = InstrumentId::from("EX.A");
        apply_book_from_levels(
            &mut graph,
            "EX.A",
            vec![(100.0, 4.0), (99.0, 6.0)],
            vec![(102.0, 2.0)],
        );
        let notifications = graph.set_own_resting_orders(
            &instrument,
            OwnRestingOrders::from_orders([(Side::Buy, 100.0, 4.0)]),
        );
        assert_notification(&notifications, EXCLUDING, true, false);
        assert_eq!(value(&graph, EXCLUDING), Some(100.5));
        assert_eq!(value(&graph, ID), Some(101.0));

        // A side holding only our orders is empty.
        graph.set_own_resting_orders(
            &instrument,
            OwnRestingOrders::from_orders([(Side::Sell, 102.0, 2.0)]),
        );
        assert_eq!(value(&graph, EXCLUDING), None);
    }
}

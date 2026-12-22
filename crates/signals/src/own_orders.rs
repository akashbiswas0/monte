//! The strategy's own resting orders, as a signal sees them.
//!
//! A live venue's book shows every resting order, ours included, so a signal
//! that prices the rest of the market takes our quantity back off it. The
//! strategy hands the graph its orders the venue has on the book; signal
//! sampling and simulation hand it none, since the recorded books they replay
//! never show this strategy's orders.

use monte_core::Side;
use monte_feed::FeedBookLevel;

/// Prices within this relative distance are one level: an order's price and
/// the book's can differ in the last bits after tick rounding.
const SAME_PRICE_RELATIVE_TOLERANCE: f64 = 1e-9;

/// Levels per side a signal keeps to recompute when only our orders change.
/// Our orders rest on a handful of levels at most; a side whose kept levels
/// are all ours is treated as empty.
pub(crate) const KEPT_LEVELS: usize = 16;

/// Our resting quantity on one instrument, summed by price, best price first
/// on each side.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OwnRestingOrders {
    bids: Vec<OwnLevel>,
    asks: Vec<OwnLevel>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OwnLevel {
    pub price: f64,
    pub quantity: f64,
}

impl OwnRestingOrders {
    /// Orders as `(side, price, remaining quantity)`. Orders at one price
    /// are summed; a non-positive or non-finite quantity or price is skipped.
    pub fn from_orders(orders: impl IntoIterator<Item = (Side, f64, f64)>) -> Self {
        let mut own = Self::default();
        for (side, price, quantity) in orders {
            if !(price.is_finite() && price > 0.0 && quantity.is_finite() && quantity > 0.0) {
                continue;
            }
            let levels = match side {
                Side::Buy => &mut own.bids,
                Side::Sell => &mut own.asks,
            };
            match levels
                .iter_mut()
                .find(|level| same_price(level.price, price))
            {
                Some(level) => level.quantity += quantity,
                None => levels.push(OwnLevel { price, quantity }),
            }
        }
        own.bids.sort_by(|a, b| b.price.total_cmp(&a.price));
        own.asks.sort_by(|a, b| a.price.total_cmp(&b.price));
        own
    }

    pub fn is_empty(&self) -> bool {
        self.bids.is_empty() && self.asks.is_empty()
    }

    pub fn levels(&self, side: Side) -> &[OwnLevel] {
        match side {
            Side::Buy => &self.bids,
            Side::Sell => &self.asks,
        }
    }

    /// Our resting quantity at `price` on `side`.
    pub fn quantity_at(&self, side: Side, price: f64) -> f64 {
        self.levels(side)
            .iter()
            .find(|level| same_price(level.price, price))
            .map_or(0.0, |level| level.quantity)
    }
}

pub(crate) fn same_price(a: f64, b: f64) -> bool {
    (a - b).abs() <= SAME_PRICE_RELATIVE_TOLERANCE * a.abs().max(b.abs())
}

/// One aggregate book level, kept by a signal that takes our orders off it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct KeptLevel {
    pub(crate) price: f64,
    pub(crate) quantity: f64,
}

impl From<&FeedBookLevel> for KeptLevel {
    fn from(level: &FeedBookLevel) -> Self {
        Self {
            price: level.price,
            quantity: level.quantity(),
        }
    }
}

/// Replaces `kept` with the best `count` of a side's `levels`.
pub(crate) fn keep_levels<'a>(
    kept: &mut Vec<KeptLevel>,
    levels: impl IntoIterator<Item = &'a FeedBookLevel>,
    count: usize,
) {
    kept.clear();
    kept.extend(levels.into_iter().take(count).map(KeptLevel::from));
}

/// A side's levels, best first, once our quantity is taken off each, skipping
/// any it empties.
pub(crate) fn levels_without_own<'a>(
    levels: &'a [KeptLevel],
    side: Side,
    own: Option<&'a OwnRestingOrders>,
) -> impl Iterator<Item = KeptLevel> + 'a {
    let own = own.filter(|own| !own.levels(side).is_empty());
    levels.iter().filter_map(move |level| {
        let Some(own) = own else {
            return Some(*level);
        };
        let quantity = level.quantity - own.quantity_at(side, level.price);
        // What is left after taking off our own whole quantity is rounding,
        // not someone else's order.
        (quantity > level.quantity * 1e-9).then_some(KeptLevel {
            price: level.price,
            quantity,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_orders_at_one_price_and_sorts_best_first() {
        let own = OwnRestingOrders::from_orders([
            (Side::Buy, 0.009035, 1_000.0),
            (Side::Buy, 0.009040000000000001, 4_000.0),
            (Side::Buy, 0.00904, 500.0),
            (Side::Sell, 0.009050, 2_000.0),
            (Side::Sell, 0.009045, 3_000.0),
        ]);
        assert_eq!(
            own.levels(Side::Buy),
            &[
                OwnLevel {
                    price: 0.009040000000000001,
                    quantity: 4_500.0
                },
                OwnLevel {
                    price: 0.009035,
                    quantity: 1_000.0
                },
            ]
        );
        assert_eq!(own.levels(Side::Sell)[0].price, 0.009045);
        assert_eq!(own.quantity_at(Side::Buy, 0.00904), 4_500.0);
        assert_eq!(own.quantity_at(Side::Sell, 0.00904), 0.0);
    }

    #[test]
    fn skips_empty_and_invalid_orders() {
        let own = OwnRestingOrders::from_orders([
            (Side::Buy, 1.0, 0.0),
            (Side::Buy, 0.0, 5.0),
            (Side::Sell, f64::NAN, 5.0),
            (Side::Sell, 2.0, f64::INFINITY),
        ]);
        assert!(own.is_empty());
    }
}

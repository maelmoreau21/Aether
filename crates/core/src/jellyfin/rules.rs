//! Who follows whom, without database or network.
//!
//! Three opinions are compared: ours, theirs, and the last one both sides agreed on (`jellyfin_items`).
//! The side that moved away from the agreement is followed, if the chosen direction allows it.
//!
//! Aether never loses anything because of the other side: what is unticked, unrated or reset over there
//! stays here. A server that was reinstalled comes back empty, and people untick a film to watch it again.
//! What the member removes here is removed there.

use serde::{Deserialize, Serialize};

/// Seen from Aether: `Import` only reads the other side, `Export` only writes to it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Direction {
    #[default]
    Both,
    Import,
    Export,
}

impl Direction {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Both => "both",
            Self::Import => "import",
            Self::Export => "export",
        }
    }

    pub(crate) fn parse(value: &str) -> Self {
        match value {
            "import" => Self::Import,
            "export" => Self::Export,
            _ => Self::Both,
        }
    }

    pub(crate) fn reads(self) -> bool {
        self != Self::Export
    }

    pub(crate) fn writes(self) -> bool {
        self != Self::Import
    }
}

/// What a member thinks of a title, on one side.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Opinion {
    pub(super) watched: bool,
    pub(super) favorite: bool,
    /// Half stars, from 1 to 10: five stars here, a mark out of ten there.
    pub(super) rating: Option<i64>,
    /// Where to resume, in seconds; 0 when there is nothing to resume.
    pub(super) position: f64,
}

/// What must change on one side. An absent field is left alone.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Change {
    pub(super) watched: Option<bool>,
    pub(super) favorite: Option<bool>,
    /// 0 removes the rating.
    pub(super) rating: Option<i64>,
    pub(super) position: Option<f64>,
}

impl Change {
    pub(super) fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct Plan {
    pub(super) here: Change,
    pub(super) there: Change,
    /// The agreement once both changes are made.
    pub(super) agreed: Opinion,
}

/// Two positions this close are the same moment: players report every few seconds.
const SAME_MOMENT: f64 = 5.0;

fn moved(a: f64, b: f64) -> bool {
    (a - b).abs() > SAME_MOMENT
}

/// One box ticked or not on both sides: (tick here, change there, agreement).
fn tick(
    direction: Direction,
    before: bool,
    ours: bool,
    theirs: bool,
) -> (Option<bool>, Option<bool>, bool) {
    let here = (direction.reads() && theirs && !ours && !before).then_some(true);
    let there = (direction.writes() && ours != theirs && ours != before).then_some(ours);
    // Following only the other side, its state is the reference: what the member unticks here must not
    // come back at the next pass.
    let agreed = match direction {
        Direction::Import => theirs,
        _ => ours || here.is_some(),
    };
    (here, there, agreed)
}

/// `ours_at` and `theirs_at`: when each side was last played, to decide between two moved positions.
pub(super) fn settle(
    direction: Direction,
    base: Option<&Opinion>,
    ours: &Opinion,
    theirs: &Opinion,
    ours_at: i64,
    theirs_at: i64,
) -> Plan {
    let mut plan = Plan::default();
    let blank = Opinion::default();
    let before = base.unwrap_or(&blank);
    (plan.here.watched, plan.there.watched, plan.agreed.watched) =
        tick(direction, before.watched, ours.watched, theirs.watched);
    (
        plan.here.favorite,
        plan.there.favorite,
        plan.agreed.favorite,
    ) = tick(direction, before.favorite, ours.favorite, theirs.favorite);

    // Rating.
    plan.agreed.rating = ours.rating;
    if ours.rating != theirs.rating {
        let here_moved = ours.rating != before.rating;
        let there_moved = theirs.rating.is_some() && theirs.rating != before.rating;
        if direction.reads() && there_moved && (!here_moved || !direction.writes()) {
            plan.here.rating = theirs.rating;
            plan.agreed.rating = theirs.rating;
        } else if direction.writes() && (here_moved || theirs.rating.is_none()) {
            plan.there.rating = Some(ours.rating.unwrap_or(0));
        } else if direction == Direction::Import {
            plan.agreed.rating = theirs.rating.or(before.rating);
        }
    }

    // A watched title has nothing to resume, and a mark just sent resets the position over there.
    if ours.watched || theirs.watched {
        return plan;
    }
    plan.agreed.position = match direction {
        Direction::Import if theirs.position > 0.0 => theirs.position,
        Direction::Import | Direction::Both => before.position,
        Direction::Export => ours.position,
    };
    if !moved(ours.position, theirs.position) {
        plan.agreed.position = ours.position;
        return plan;
    }
    let here_moved = moved(ours.position, before.position);
    let there_moved = theirs.position > 0.0 && moved(theirs.position, before.position);
    if direction.reads() && there_moved && (!here_moved || theirs_at > ours_at) {
        plan.here.position = Some(theirs.position);
        plan.agreed.position = theirs.position;
    } else if direction.writes() && here_moved {
        plan.there.position = Some(ours.position);
        plan.agreed.position = ours.position;
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use Direction::{Both, Export, Import};

    fn seen(watched: bool) -> Opinion {
        Opinion {
            watched,
            ..Opinion::default()
        }
    }
    fn rated(rating: Option<i64>) -> Opinion {
        Opinion {
            rating,
            ..Opinion::default()
        }
    }
    fn at(position: f64) -> Opinion {
        Opinion {
            position,
            ..Opinion::default()
        }
    }
    fn run(d: Direction, base: Option<&Opinion>, ours: &Opinion, theirs: &Opinion) -> Plan {
        settle(d, base, ours, theirs, 0, 0)
    }

    #[test]
    fn a_first_link_loses_nothing_on_either_side() {
        // (direction, ours, theirs) -> (ticked here, changed there)
        for (d, ours, theirs, here, there) in [
            (Both, false, true, Some(true), None),
            (Both, true, false, None, Some(true)),
            (Import, false, true, Some(true), None),
            (Import, true, false, None, None),
            (Export, false, true, None, None),
            (Export, true, false, None, Some(true)),
        ] {
            let plan = run(d, None, &seen(ours), &seen(theirs));
            assert_eq!(
                (plan.here.watched, plan.there.watched),
                (here, there),
                "{d:?} {ours} {theirs}"
            );
        }
        // Rated only there: kept there when Aether only writes.
        assert!(
            run(Export, None, &rated(None), &rated(Some(7)))
                .there
                .is_empty()
        );
        assert_eq!(
            run(Both, None, &rated(None), &rated(Some(7))).here.rating,
            Some(7)
        );
        // Rated on both sides: ours, unless Aether only reads.
        assert_eq!(
            run(Both, None, &rated(Some(4)), &rated(Some(7)))
                .there
                .rating,
            Some(4)
        );
        assert_eq!(
            run(Import, None, &rated(Some(4)), &rated(Some(7)))
                .here
                .rating,
            Some(7)
        );
    }

    #[test]
    fn removed_here_is_removed_there_and_never_the_reverse() {
        let base = seen(true);
        for d in [Both, Export] {
            let plan = run(d, Some(&base), &seen(false), &seen(true));
            assert_eq!(plan.there.watched, Some(false));
            assert!(plan.here.is_empty() && !plan.agreed.watched);
        }
        for d in [Both, Import, Export] {
            let plan = run(d, Some(&base), &seen(true), &seen(false));
            assert!(plan.here.is_empty() && plan.there.is_empty(), "{d:?}");
            assert!(
                run(d, Some(&rated(Some(6))), &rated(Some(6)), &rated(None))
                    .here
                    .is_empty()
            );
            assert!(
                run(d, Some(&at(300.0)), &at(300.0), &at(0.0))
                    .here
                    .is_empty()
            );
        }
        assert_eq!(
            run(Both, Some(&rated(Some(6))), &rated(None), &rated(Some(6)))
                .there
                .rating,
            Some(0)
        );
    }

    #[test]
    fn a_one_way_link_stays_still_after_a_local_change() {
        // Unticked here while only reading: it does not come back, pass after pass.
        let mut base = seen(true);
        for _ in 0..3 {
            let plan = run(Import, Some(&base), &seen(false), &seen(true));
            assert!(plan.here.is_empty() && plan.there.is_empty());
            base = plan.agreed;
        }
        // Watched again over there, it does.
        let plan = run(Import, Some(&base), &seen(false), &seen(false));
        let plan = run(Import, Some(&plan.agreed), &seen(false), &seen(true));
        assert_eq!(plan.here.watched, Some(true));
        // Changed over there while only writing: left alone, pass after pass.
        let mut base = rated(Some(6));
        for _ in 0..3 {
            let plan = run(Export, Some(&base), &rated(Some(6)), &rated(Some(9)));
            assert!(plan.here.is_empty() && plan.there.is_empty());
            base = plan.agreed;
        }
        assert_eq!(
            run(Export, Some(&base), &rated(Some(8)), &rated(Some(9)))
                .there
                .rating,
            Some(8)
        );
    }

    #[test]
    fn whoever_changed_the_rating_is_followed() {
        let base = rated(Some(6));
        let both = |ours, theirs| {
            let plan = run(Both, Some(&base), &rated(ours), &rated(theirs));
            (plan.here.rating, plan.there.rating, plan.agreed.rating)
        };
        assert_eq!(both(Some(6), Some(9)), (Some(9), None, Some(9)));
        assert_eq!(both(Some(8), Some(6)), (None, Some(8), Some(8)));
        assert_eq!(both(Some(8), Some(9)), (None, Some(8), Some(8)));
        assert_eq!(both(Some(8), Some(8)), (None, None, Some(8)));
        // Lost over there: it goes back.
        assert_eq!(both(Some(6), None), (None, Some(6), Some(6)));
    }

    #[test]
    fn resuming_follows_the_last_viewing() {
        let base = at(100.0);
        let go = |d, ours: f64, theirs: f64, ours_at, theirs_at| {
            let plan = settle(d, Some(&base), &at(ours), &at(theirs), ours_at, theirs_at);
            (
                plan.here.position,
                plan.there.position,
                plan.agreed.position,
            )
        };
        assert_eq!(go(Both, 100.0, 400.0, 1, 2), (Some(400.0), None, 400.0));
        assert_eq!(go(Both, 400.0, 100.0, 2, 1), (None, Some(400.0), 400.0));
        assert_eq!(go(Both, 300.0, 400.0, 1, 2), (Some(400.0), None, 400.0));
        assert_eq!(go(Both, 300.0, 400.0, 2, 1), (None, Some(300.0), 300.0));
        // A few seconds are not a change.
        assert_eq!(go(Both, 103.0, 100.0, 2, 1).0, None);
        assert_eq!(go(Both, 103.0, 100.0, 2, 1).1, None);
        // Taken out of "Continue watching" here: there too.
        assert_eq!(go(Both, 0.0, 100.0, 2, 1), (None, Some(0.0), 0.0));
        assert_eq!(go(Import, 400.0, 100.0, 2, 1), (None, None, 100.0));
        assert_eq!(go(Import, 300.0, 400.0, 1, 2).0, Some(400.0));
        assert_eq!(go(Export, 100.0, 400.0, 1, 2), (None, None, 100.0));
        assert_eq!(go(Export, 300.0, 400.0, 1, 2), (None, Some(300.0), 300.0));
        // Watched to the end on one side: no position is copied over it.
        let plan = run(Both, Some(&base), &at(100.0), &seen(true));
        assert_eq!((plan.here.position, plan.there.position), (None, None));
    }

    #[test]
    fn a_settled_title_stays_settled() {
        // Whatever the start, once a plan is carried out the next pass has nothing to do.
        let marks = [None, Some(4), Some(9)];
        for d in [Both, Import, Export] {
            for n in 0..64 * 27 {
                let bit = |i: usize| (n >> i) & 1 == 1;
                let side = |i: usize, mark: usize| Opinion {
                    watched: bit(i),
                    favorite: bit(i + 1),
                    rating: marks[mark % 3],
                    position: if bit(i) {
                        0.0
                    } else {
                        60.0 * ((n + i) % 5) as f64
                    },
                };
                let m = n / 64;
                let (mut base, mut ours, mut theirs) = (side(0, m), side(2, m / 3), side(4, m / 9));
                // Two passes: a title unticked over there only gets its position at the second.
                for _ in 0..2 {
                    let plan = run(d, Some(&base), &ours, &theirs);
                    for (state, change) in [(&mut ours, &plan.here), (&mut theirs, &plan.there)] {
                        state.watched = change.watched.unwrap_or(state.watched);
                        state.favorite = change.favorite.unwrap_or(state.favorite);
                        state.position = change.position.unwrap_or(state.position);
                        if let Some(rating) = change.rating {
                            state.rating = (rating > 0).then_some(rating);
                        }
                        if state.watched {
                            state.position = 0.0;
                        }
                    }
                    base = plan.agreed;
                }
                let next = run(d, Some(&base), &ours, &theirs);
                assert!(
                    next.here.is_empty() && next.there.is_empty(),
                    "{d:?} {base:?} {ours:?} {theirs:?} {next:?}"
                );
            }
        }
    }
}

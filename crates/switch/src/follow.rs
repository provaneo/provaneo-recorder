//! Waiting for work, and deciding what to do with a plan that arrives.
//!
//! A runner that waits is the half of the off switch the product did not have: the
//! control plane compiles and signs a plan and hands its steps over, and until now
//! somebody had to type the plan's identifier on the machine that holds the credentials.
//! Nothing here talks to anything. It answers the two questions a waiting runner asks,
//! so that both can be tested without a network: how long to wait, and whether a plan in
//! this state is one to carry out.

/// How long to wait before asking again.
///
/// Polling at a fixed interval is cheap when there is work and wasteful when there is
/// not, and an off switch is idle almost all of the time. So an empty answer waits longer
/// each time, up to a ceiling, and the first answer carrying work drops it back to the
/// floor: an incident is exactly when a runner must not be in the middle of a long sleep.
#[derive(Debug, Clone, Copy)]
pub struct Waiting {
    floor_ms: u64,
    ceiling_ms: u64,
    current_ms: u64,
}

impl Waiting {
    pub fn new(floor_ms: u64, ceiling_ms: u64) -> Self {
        let floor_ms = floor_ms.max(1);
        Self {
            floor_ms,
            ceiling_ms: ceiling_ms.max(floor_ms),
            current_ms: floor_ms,
        }
    }

    /// The wait after an answer. `carried` says whether that answer held work.
    pub fn next(&mut self, carried: bool) -> u64 {
        if carried {
            self.current_ms = self.floor_ms;
        } else {
            self.current_ms = (self.current_ms * 2).min(self.ceiling_ms);
        }
        self.current_ms
    }

    pub fn now_ms(&self) -> u64 {
        self.current_ms
    }
}

/// What a runner does with a plan it has been handed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handling {
    /// Somebody promoted it, so its steps are waiting for a machine that holds the
    /// credentials. This is the only state a runner acts on.
    CarryOut,
    /// A preview. A RUNNER NEVER PROMOTES ONE: promotion takes a scope an executor key
    /// does not hold, and the guardrail that compares the typed name belongs where the
    /// person typed it. A runner that promoted its own work would be an agent switching
    /// agents off on nobody's instruction.
    NotPromoted,
    /// Finished, one way or another. Partial is in here on purpose: it is sticky, and a
    /// runner picking it up again would quietly retry an incident nobody has looked at.
    Settled,
    /// A state this build does not know. Left alone and named, rather than guessed at.
    Unknown,
}

pub fn handling(state: &str) -> Handling {
    match state {
        "executing" => Handling::CarryOut,
        "planned" => Handling::NotPromoted,
        "completed" | "partial" | "compensated" | "cancelled" => Handling::Settled,
        _ => Handling::Unknown,
    }
}

/// The steps this process has already carried out.
///
/// A STEP STAYS ON THE WORK LIST UNTIL A RESULT IS REPORTED FOR IT. So where reporting is
/// the thing that is broken, and a result has been sent its three times without landing,
/// the control plane still has that step waiting. Without this the runner would perform it
/// against the estate again on every pass, for as long as the reporting fault lasted: an
/// estate asked the same thing every few seconds because of a fault that has nothing to do
/// with it. A plan is picked up again freely once this process restarts, which is the
/// right side to err on: a human has looked by then.
#[derive(Debug, Default)]
pub struct CarriedHere {
    done: std::collections::BTreeSet<String>,
}

impl CarriedHere {
    /// Which of these steps are still this runner's to carry out, and remembers them.
    ///
    /// `None` means every step named has already been carried out here, so there is
    /// nothing to do and the results are what did not land.
    pub fn waiting(&mut self, named: &[String]) -> Option<std::collections::BTreeSet<String>> {
        let fresh: std::collections::BTreeSet<String> = named
            .iter()
            .filter(|id| !self.done.contains(*id))
            .cloned()
            .collect();
        if fresh.is_empty() {
            return None;
        }
        for id in &fresh {
            self.done.insert(id.clone());
        }
        Some(fresh)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_answer_waits_longer_each_time_up_to_the_ceiling() {
        let mut waiting = Waiting::new(5_000, 60_000);
        assert_eq!(waiting.next(false), 10_000);
        assert_eq!(waiting.next(false), 20_000);
        assert_eq!(waiting.next(false), 40_000);
        assert_eq!(waiting.next(false), 60_000);
        assert_eq!(waiting.next(false), 60_000, "it stops at the ceiling");
    }

    #[test]
    fn work_drops_the_wait_back_to_the_floor() {
        let mut waiting = Waiting::new(5_000, 60_000);
        waiting.next(false);
        waiting.next(false);
        assert_eq!(waiting.next(true), 5_000);
    }

    #[test]
    fn a_floor_above_the_ceiling_is_not_a_wait_of_zero() {
        let mut waiting = Waiting::new(30_000, 1_000);
        assert_eq!(waiting.now_ms(), 30_000);
        assert_eq!(waiting.next(false), 30_000);
    }

    #[test]
    fn a_step_already_carried_out_here_is_not_carried_out_again() {
        let mut carried = CarriedHere::default();
        let first = ["rvs_1".to_string(), "rvs_2".to_string()];
        assert_eq!(carried.waiting(&first).expect("both are new").len(), 2);
        assert!(
            carried.waiting(&first).is_none(),
            "the same two steps arriving again are the same work, not new work"
        );
        let mixed = ["rvs_2".to_string(), "rvs_3".to_string()];
        let still = carried.waiting(&mixed).expect("one of them is new");
        assert_eq!(
            still.into_iter().collect::<Vec<_>>(),
            vec!["rvs_3".to_string()],
            "the new step is carried out and the old one is left alone"
        );
    }

    #[test]
    fn only_a_promoted_plan_is_carried_out() {
        assert_eq!(handling("executing"), Handling::CarryOut);
        assert_eq!(handling("planned"), Handling::NotPromoted);
        for settled in ["completed", "partial", "compensated", "cancelled"] {
            assert_eq!(handling(settled), Handling::Settled, "{settled}");
        }
        assert_eq!(handling("something_later"), Handling::Unknown);
    }
}

//! When the Mermaid renderer frame is loaded, loaded again or given up, and which diagram it draws
//! next. A pure state machine: `mermaid::bridge` feeds it events and carries out its actions, so
//! native tests cover the timing without a browser or a real clock.

use std::collections::VecDeque;
use std::time::Duration;

/// How long a loaded frame may take to say `ready`; after that the load failed.
pub const READY_GRACE: Duration = Duration::from_secs(2);
/// The pause after each failed load that is tried again. One more failure ends the round.
pub const RETRY_PAUSES: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(3)];
/// How long one round of loads may take, retries and pauses included.
pub const ROUND_LIMIT: Duration = Duration::from_secs(30);
/// How long the frame may take to draw one diagram; waiting behind others does not count.
pub const DRAW_LIMIT: Duration = Duration::from_secs(10);

/// What happened in the browser. An event of an old load, round or request changes nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkEvent {
    Enqueue(u32),
    Cancel(u32),
    /// The iframe fired `load`, which an error page does too.
    Loaded {
        load: u32,
    },
    /// The renderer in the frame runs.
    Ready {
        load: u32,
    },
    Reply(u32),
    Retry,
    Timer(LinkTimer),
}

/// A running timer, with what it was started for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkTimer {
    ReadyGrace { load: u32 },
    RetryPause { load: u32 },
    RoundLimit { round: u32 },
    DrawLimit { id: u32 },
}

/// What the browser side must do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkAction {
    /// Show a new frame in place of the old one.
    Mount {
        load: u32,
    },
    /// Give this request to the frame.
    Send(u32),
    Notify {
        ids: Vec<u32>,
        event: LinkNotice,
    },
    StartTimer {
        timer: LinkTimer,
        after: Duration,
    },
}

/// News for waiting diagrams.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkNotice {
    /// The renderer did not load. The request stays queued.
    RendererFailed,
    /// The request waits for the renderer again.
    Restarted,
    /// The frame did not answer this request in time. The request is over.
    DrawTimedOut,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Idle,
    Loading,
    Ready,
    Failed,
}

/// The one scheduler of the renderer frame. A round is a run of loads that ends in `Ready` or
/// `Failed`; round and load numbers only go up, so late events are recognised.
#[derive(Debug, Default)]
pub struct FrameLink {
    phase: Phase,
    round: u32,
    load: u32,
    failed_loads: usize,
    queue: VecDeque<u32>,
    drawing: Option<u32>,
}

impl FrameLink {
    /// The request the frame is busy with: the only one whose reply counts.
    pub fn drawing(&self) -> Option<u32> {
        self.drawing
    }

    /// Takes one event and returns what to do, in order.
    pub fn on(&mut self, event: LinkEvent) -> Vec<LinkAction> {
        match event {
            LinkEvent::Enqueue(id) => self.enqueue(id),
            LinkEvent::Cancel(id) => {
                // The one being drawn keeps its place: the frame is still busy with it.
                self.queue.retain(|queued| *queued != id);
                Vec::new()
            }
            LinkEvent::Loaded { load } if self.is_loading(load) => vec![LinkAction::StartTimer {
                timer: LinkTimer::ReadyGrace { load },
                after: READY_GRACE,
            }],
            LinkEvent::Ready { load } => self.ready(load),
            LinkEvent::Reply(id) if self.drawing == Some(id) => {
                self.drawing = None;
                self.send_next()
            }
            LinkEvent::Retry if self.phase == Phase::Failed => self.begin_round(),
            LinkEvent::Timer(timer) => self.timer_ended(timer),
            LinkEvent::Loaded { .. } | LinkEvent::Reply(_) | LinkEvent::Retry => Vec::new(),
        }
    }

    fn is_loading(&self, load: u32) -> bool {
        self.phase == Phase::Loading && self.load == load
    }

    fn enqueue(&mut self, id: u32) -> Vec<LinkAction> {
        // The round begins before the request joins: only the earlier ones need to hear of it.
        let mut actions = match self.phase {
            Phase::Idle | Phase::Failed => self.begin_round(),
            Phase::Loading | Phase::Ready => Vec::new(),
        };
        self.queue.push_back(id);
        actions.extend(self.send_next());
        actions
    }

    fn ready(&mut self, load: u32) -> Vec<LinkAction> {
        let awaited = matches!(self.phase, Phase::Loading | Phase::Failed) && self.load == load;
        if !awaited {
            return Vec::new();
        }
        self.phase = Phase::Ready;
        let mut actions = self.notify_queue(LinkNotice::Restarted);
        actions.extend(self.send_next());
        actions
    }

    fn timer_ended(&mut self, timer: LinkTimer) -> Vec<LinkAction> {
        match timer {
            LinkTimer::ReadyGrace { load } if self.is_loading(load) => self.load_failed(),
            LinkTimer::RetryPause { load } if self.is_loading(load) => vec![self.mount()],
            LinkTimer::RoundLimit { round }
                if self.phase == Phase::Loading && self.round == round =>
            {
                self.fail()
            }
            LinkTimer::DrawLimit { id } if self.drawing == Some(id) => {
                self.drawing = None;
                let mut actions = vec![LinkAction::Notify {
                    ids: vec![id],
                    event: LinkNotice::DrawTimedOut,
                }];
                // The frame is stuck on it, so even an empty queue needs a new one.
                actions.extend(self.begin_round());
                actions
            }
            _ => Vec::new(),
        }
    }

    fn begin_round(&mut self) -> Vec<LinkAction> {
        self.phase = Phase::Loading;
        self.round += 1;
        self.failed_loads = 0;
        let mut actions = self.notify_queue(LinkNotice::Restarted);
        actions.push(self.mount());
        actions.push(LinkAction::StartTimer {
            timer: LinkTimer::RoundLimit { round: self.round },
            after: ROUND_LIMIT,
        });
        actions
    }

    fn mount(&mut self) -> LinkAction {
        self.load += 1;
        LinkAction::Mount { load: self.load }
    }

    fn load_failed(&mut self) -> Vec<LinkAction> {
        let pause = RETRY_PAUSES.get(self.failed_loads);
        self.failed_loads += 1;
        match pause {
            Some(pause) => vec![LinkAction::StartTimer {
                timer: LinkTimer::RetryPause { load: self.load },
                after: *pause,
            }],
            None => self.fail(),
        }
    }

    /// Gives the round up. The queue stays: a late `ready` or a new round still draws it.
    fn fail(&mut self) -> Vec<LinkAction> {
        self.phase = Phase::Failed;
        self.notify_queue(LinkNotice::RendererFailed)
    }

    fn send_next(&mut self) -> Vec<LinkAction> {
        if self.phase != Phase::Ready || self.drawing.is_some() {
            return Vec::new();
        }
        let Some(id) = self.queue.pop_front() else {
            return Vec::new();
        };
        self.drawing = Some(id);
        vec![
            LinkAction::Send(id),
            LinkAction::StartTimer {
                timer: LinkTimer::DrawLimit { id },
                after: DRAW_LIMIT,
            },
        ]
    }

    fn notify_queue(&self, event: LinkNotice) -> Vec<LinkAction> {
        if self.queue.is_empty() {
            return Vec::new();
        }
        let ids = self.queue.iter().copied().collect();
        vec![LinkAction::Notify { ids, event }]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `FrameLink` with a clock that jumps from timer to timer, and a log of its actions.
    #[derive(Default)]
    struct Simulation {
        link: FrameLink,
        now: Duration,
        timers: Vec<(Duration, LinkTimer)>,
        log: Vec<(Duration, LinkAction)>,
    }

    impl Simulation {
        /// A frame that is ready (load 1), with nothing to draw.
        fn ready() -> Self {
            let mut sim = Self::with_requests(1..=1);
            sim.on(LinkEvent::Ready { load: 1 });
            sim.on(LinkEvent::Reply(1));
            sim.log.clear();
            sim
        }

        /// Requests waiting for load 1.
        fn with_requests(ids: impl IntoIterator<Item = u32>) -> Self {
            let mut sim = Self::default();
            for id in ids {
                sim.on(LinkEvent::Enqueue(id));
            }
            sim
        }

        /// Load 1 never answers and request 1 waits, 30 s later.
        fn failed() -> Self {
            let mut sim = Self::with_requests([1]);
            sim.wait(30);
            assert_eq!(sim.notices(LinkNotice::RendererFailed), [(30, vec![1])]);
            sim.log.clear();
            sim
        }

        fn on(&mut self, event: LinkEvent) -> Vec<LinkAction> {
            let actions = self.link.on(event);
            for action in &actions {
                if let LinkAction::StartTimer { timer, after } = action {
                    self.timers.push((self.now + *after, *timer));
                }
                self.log.push((self.now, action.clone()));
            }
            actions
        }

        /// Lets `seconds` pass and fires the timers that end in that time, in order.
        fn wait(&mut self, seconds: u64) {
            let end = self.now + Duration::from_secs(seconds);
            while let Some(next) = (0..self.timers.len())
                .filter(|i| self.timers[*i].0 <= end)
                .min_by_key(|i| self.timers[*i].0)
            {
                let (at, timer) = self.timers.remove(next);
                self.now = at;
                self.on(LinkEvent::Timer(timer));
            }
            self.now = end;
        }

        /// The current frame shows an error page: `load` without `ready`.
        fn load_error_page(&mut self, load: u32) {
            self.on(LinkEvent::Loaded { load });
        }

        /// `(second, load)` of every mounted frame.
        fn mounts(&self) -> Vec<(u64, u32)> {
            self.pick(|action| match action {
                LinkAction::Mount { load } => Some(*load),
                _ => None,
            })
        }

        /// `(second, id)` of every request given to the frame.
        fn sends(&self) -> Vec<(u64, u32)> {
            self.pick(|action| match action {
                LinkAction::Send(id) => Some(*id),
                _ => None,
            })
        }

        /// `(second, ids)` of every notice of this kind.
        fn notices(&self, kind: LinkNotice) -> Vec<(u64, Vec<u32>)> {
            self.pick(|action| match action {
                LinkAction::Notify { ids, event } if *event == kind => Some(ids.clone()),
                _ => None,
            })
        }

        fn pick<T>(&self, wanted: impl Fn(&LinkAction) -> Option<T>) -> Vec<(u64, T)> {
            self.log
                .iter()
                .filter_map(|(at, action)| Some((at.as_secs(), wanted(action)?)))
                .collect()
        }
    }

    #[test]
    fn first_load_failed_second_ready_draws_the_queue() {
        let mut sim = Simulation::with_requests([1, 2]);

        sim.load_error_page(1);
        sim.wait(3);
        sim.on(LinkEvent::Ready { load: 2 });
        sim.on(LinkEvent::Reply(1));

        assert_eq!(sim.mounts(), [(0, 1), (3, 2)]);
        assert_eq!(sim.sends(), [(3, 1), (3, 2)]);
        assert_eq!(sim.notices(LinkNotice::RendererFailed), []);
    }

    #[test]
    fn three_failed_loads_fail_at_10_s() {
        let mut sim = Simulation::with_requests([1, 2]);

        sim.load_error_page(1);
        sim.wait(3);
        sim.load_error_page(2);
        sim.wait(5);
        sim.load_error_page(3);
        sim.wait(60);

        assert_eq!(sim.mounts(), [(0, 1), (3, 2), (8, 3)]);
        assert_eq!(
            sim.notices(LinkNotice::RendererFailed),
            [(10, vec![1, 2])],
            "told once"
        );
    }

    #[test]
    fn first_load_failed_second_hangs_fails_at_30_s() {
        let mut sim = Simulation::with_requests([1]);

        sim.load_error_page(1);
        sim.wait(60);

        assert_eq!(sim.mounts(), [(0, 1), (3, 2)]);
        assert_eq!(sim.notices(LinkNotice::RendererFailed), [(30, vec![1])]);
    }

    #[test]
    fn round_limit_during_a_retry_pause_fails_and_mounts_nothing_later() {
        let mut sim = second_load();

        // Load 2 fails at 28 s, so its pause would end at 31 s.
        sim.wait(23);
        sim.load_error_page(2);
        sim.wait(60);

        assert_eq!(sim.notices(LinkNotice::RendererFailed), [(30, vec![1])]);
        assert_eq!(sim.mounts(), [(0, 1), (3, 2)]);
    }

    #[test]
    fn loaded_without_ready_once_failed_does_nothing() {
        let mut sim = Simulation::failed();

        assert_eq!(sim.on(LinkEvent::Loaded { load: 1 }), []);
        sim.wait(60);

        assert_eq!(sim.log, []);
    }

    /// Load 1 failed and load 2 is loading.
    fn second_load() -> Simulation {
        let mut sim = Simulation::with_requests([1]);
        sim.load_error_page(1);
        sim.wait(3);
        assert_eq!(sim.mounts(), [(0, 1), (3, 2)]);
        sim
    }

    #[test]
    fn loaded_of_an_old_load_does_nothing() {
        assert_eq!(second_load().on(LinkEvent::Loaded { load: 1 }), []);
    }

    #[test]
    fn ready_of_an_old_load_does_nothing() {
        assert_eq!(second_load().on(LinkEvent::Ready { load: 1 }), []);
    }

    #[test]
    fn ready_grace_of_an_old_load_does_nothing() {
        let old = LinkTimer::ReadyGrace { load: 1 };

        assert_eq!(second_load().on(LinkEvent::Timer(old)), []);
    }

    #[test]
    fn retry_pause_of_an_old_load_does_nothing() {
        let old = LinkTimer::RetryPause { load: 1 };

        assert_eq!(second_load().on(LinkEvent::Timer(old)), []);
    }

    #[test]
    fn round_limit_of_an_old_round_does_nothing() {
        let mut sim = Simulation::failed();
        sim.on(LinkEvent::Retry);
        let old = LinkTimer::RoundLimit { round: 1 };

        assert_eq!(sim.on(LinkEvent::Timer(old)), []);
    }

    #[test]
    fn draw_limit_of_an_answered_request_does_nothing() {
        let old = LinkTimer::DrawLimit { id: 1 };

        assert_eq!(Simulation::ready().on(LinkEvent::Timer(old)), []);
    }

    #[test]
    fn twenty_new_requests_once_failed_start_one_round() {
        let mut sim = Simulation::failed();

        for id in 2..=21 {
            sim.on(LinkEvent::Enqueue(id));
        }

        assert_eq!(sim.mounts(), [(30, 2)]);
        assert_eq!(sim.notices(LinkNotice::Restarted), [(30, vec![1])]);
    }

    #[test]
    fn retry_once_failed_starts_a_full_round_for_all_waiting_diagrams() {
        let mut sim = Simulation::with_requests([1, 2]);
        sim.wait(30);
        sim.log.clear();

        sim.on(LinkEvent::Retry);
        sim.wait(60);

        assert_eq!(sim.mounts(), [(30, 2)]);
        assert_eq!(sim.notices(LinkNotice::Restarted), [(30, vec![1, 2])]);
        assert_eq!(sim.notices(LinkNotice::RendererFailed), [(60, vec![1, 2])]);
    }

    #[test]
    fn retry_while_loading_or_ready_does_nothing() {
        assert_eq!(second_load().on(LinkEvent::Retry), []);
        assert_eq!(Simulation::ready().on(LinkEvent::Retry), []);
    }

    #[test]
    fn cancelled_queued_request_is_never_sent() {
        let mut sim = Simulation::with_requests([1, 2, 3]);

        sim.on(LinkEvent::Cancel(2));
        sim.on(LinkEvent::Ready { load: 1 });
        sim.on(LinkEvent::Reply(1));
        sim.on(LinkEvent::Reply(3));

        assert_eq!(sim.sends(), [(0, 1), (0, 3)]);
    }

    #[test]
    fn cancelled_drawing_keeps_its_place_until_the_reply() {
        let mut sim = Simulation::ready();
        sim.on(LinkEvent::Enqueue(2));
        sim.on(LinkEvent::Enqueue(3));

        assert_eq!(sim.on(LinkEvent::Cancel(2)), []);
        sim.wait(5);
        assert_eq!(sim.sends(), [(0, 2)], "the frame is still busy");
        sim.on(LinkEvent::Reply(2));

        assert_eq!(sim.sends(), [(0, 2), (5, 3)]);
    }

    #[test]
    fn reply_to_another_request_does_nothing() {
        let mut sim = Simulation::ready();
        sim.on(LinkEvent::Enqueue(2));
        sim.on(LinkEvent::Enqueue(3));

        assert_eq!(sim.on(LinkEvent::Reply(3)), []);
        assert_eq!(sim.link.drawing(), Some(2));
    }

    #[test]
    fn late_ready_once_failed_draws_the_queue() {
        let mut sim = Simulation::failed();

        sim.on(LinkEvent::Ready { load: 1 });

        assert_eq!(sim.notices(LinkNotice::Restarted), [(30, vec![1])]);
        assert_eq!(sim.sends(), [(30, 1)]);
        assert_eq!(sim.mounts(), []);
    }

    #[test]
    fn ready_during_a_retry_pause_draws_the_queue_and_mounts_nothing() {
        let mut sim = Simulation::with_requests([1]);
        sim.load_error_page(1);
        sim.wait(2);

        sim.on(LinkEvent::Ready { load: 1 });
        sim.on(LinkEvent::Reply(1));
        sim.wait(60);

        assert_eq!(sim.sends(), [(2, 1)]);
        assert_eq!(sim.mounts(), [(0, 1)]);
    }

    #[test]
    fn ready_before_loaded_is_not_a_failed_load() {
        let mut sim = Simulation::with_requests([1]);

        sim.on(LinkEvent::Ready { load: 1 });
        sim.on(LinkEvent::Loaded { load: 1 });
        sim.on(LinkEvent::Reply(1));
        sim.wait(60);

        assert_eq!(sim.mounts(), [(0, 1)]);
    }

    #[test]
    fn twenty_requests_of_2_s_never_time_out() {
        let mut sim = Simulation::with_requests(1..=20);
        sim.on(LinkEvent::Ready { load: 1 });

        for id in 1..=20 {
            sim.wait(2);
            sim.on(LinkEvent::Reply(id));
        }

        assert_eq!(sim.now, Duration::from_secs(40));
        assert_eq!(sim.sends().len(), 20);
        assert_eq!(sim.notices(LinkNotice::DrawTimedOut), []);
        assert_eq!(sim.mounts(), [(0, 1)]);
    }

    #[test]
    fn silent_request_times_out_alone_and_the_next_goes_to_a_new_frame() {
        let mut sim = Simulation::with_requests([1, 2]);
        sim.on(LinkEvent::Ready { load: 1 });

        sim.wait(10);
        sim.on(LinkEvent::Ready { load: 2 });
        sim.on(LinkEvent::Reply(2));
        sim.wait(60);

        assert_eq!(sim.notices(LinkNotice::DrawTimedOut), [(10, vec![1])]);
        assert_eq!(sim.mounts(), [(0, 1), (10, 2)]);
        assert_eq!(sim.sends(), [(0, 1), (10, 2)]);
    }

    #[test]
    fn silent_last_request_still_replaces_the_stuck_frame() {
        let mut sim = Simulation::ready();
        sim.on(LinkEvent::Enqueue(2));

        sim.wait(10);

        assert_eq!(sim.notices(LinkNotice::DrawTimedOut), [(10, vec![2])]);
        assert_eq!(sim.mounts(), [(10, 2)]);
    }
}

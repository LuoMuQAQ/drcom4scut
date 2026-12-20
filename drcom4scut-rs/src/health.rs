//! Allow internal retries, but bound prolonged failure without UDP heartbeat evidence.
//! Timers use monotonic time. Resume and snapshot outages grant fresh grace.
use crate::model::LinkState;
use drcom_core::{SessionSnapshot, SessionStatus};
use std::time::{Duration, Instant};
const STALE: Duration = Duration::from_secs(180);
const UNHEALTHY_LIMIT: Duration = Duration::from_secs(600);
const STABLE: Duration = Duration::from_secs(120);
const POLL_GAP: Duration = Duration::from_secs(30);

pub struct HealthMonitor {
    last_activity: Instant,
    recovery_since: Instant,
    last_health: Option<Instant>,
    healthy_since: Option<Instant>,
    last_poll: Instant,
    observed_activity: bool,
    eap_authenticated: bool,
    scheduled_wait: bool,
    state: LinkState,
    last_sequence: Option<u64>,
    session_id: Option<u64>,
    grace_since: Instant,
}
pub struct HealthDecision {
    pub state: LinkState,
    pub restart_stalled: bool,
    pub stable: bool,
    pub monitoring_unavailable: bool,
    /// EAP 已成功。不代表 UDP 心跳健康，也不刷新停滞计时。
    pub authenticated: bool,
}

/// 界面文案。颜色用 `state`，与健康监视器内部状态可以不同：
/// EAP 已成功时对用户显示已连接，内部仍保持 Connecting，直到 UDP `Heartbeat done`。
pub struct StatusView {
    pub state: LinkState,
    pub title: &'static str,
    pub detail: &'static str,
}

pub fn status_view(decision: &HealthDecision) -> StatusView {
    match decision.state {
        LinkState::Online => StatusView {
            state: LinkState::Online,
            title: "已连接",
            detail: "校园网认证成功",
        },
        LinkState::Degraded | LinkState::Error => StatusView {
            state: LinkState::Degraded,
            title: "正在恢复",
            detail: "认证核心正在自动恢复连接",
        },
        LinkState::Waiting => StatusView {
            state: LinkState::Waiting,
            title: "等待开放",
            detail: "当前时段禁止上网，核心将按服务器规则重试",
        },
        _ if decision.authenticated => StatusView {
            state: LinkState::Online,
            title: "已连接",
            detail: "校园网已认证，正在维持连接",
        },
        _ => StatusView {
            state: LinkState::Connecting,
            title: "正在连接",
            detail: "正在进行校园网认证",
        },
    }
}
impl HealthMonitor {
    pub fn new(now: Instant) -> Self {
        Self {
            last_activity: now,
            recovery_since: now,
            last_health: None,
            healthy_since: None,
            last_poll: now,
            observed_activity: false,
            eap_authenticated: false,
            scheduled_wait: false,
            state: LinkState::Connecting,
            last_sequence: None,
            session_id: None,
            grace_since: now,
        }
    }
    pub fn observe_snapshot(
        &mut self,
        now: Instant,
        snapshot: Option<&SessionSnapshot>,
    ) -> HealthDecision {
        if now.duration_since(self.last_poll) > POLL_GAP || snapshot.is_none() {
            self.grace_since = now;
            self.last_activity = now;
            self.recovery_since = now;
            self.last_health = None;
            self.healthy_since = None;
        }
        self.last_poll = now;
        if let Some(s) = snapshot {
            if self.session_id.is_none_or(|id| id == s.id)
                && self
                    .last_sequence
                    .is_none_or(|sequence| s.sequence > sequence)
            {
                self.session_id = Some(s.id);
                self.last_sequence = Some(s.sequence);
                if let Some(activity) = s.last_activity {
                    self.observed_activity = true;
                    self.last_activity = activity.max(self.grace_since);
                }
                self.recovery_since = s.recovery_since.max(self.grace_since);
                self.last_health = s.last_health.filter(|t| *t >= self.grace_since);
                self.healthy_since = s.healthy_since.map(|t| t.max(self.grace_since));
                self.eap_authenticated = s.authenticated;
                self.scheduled_wait = s.status == SessionStatus::ScheduledWait;
                self.state = match s.status {
                    SessionStatus::Healthy if s.authenticated => LinkState::Online,
                    SessionStatus::Recovering | SessionStatus::Stopping => LinkState::Degraded,
                    SessionStatus::ScheduledWait => LinkState::Waiting,
                    _ => LinkState::Connecting,
                };
            }
        }
        let fresh_health = self
            .last_health
            .is_some_and(|t| now.duration_since(t) <= STALE);
        if self.state == LinkState::Online && !fresh_health {
            self.state = LinkState::Degraded;
            self.healthy_since = None;
        }
        if self.scheduled_wait {
            self.recovery_since = now;
        }
        HealthDecision {
            state: self.state,
            restart_stalled: snapshot.is_some()
                && !self.scheduled_wait
                && ((self.observed_activity && now.duration_since(self.last_activity) > STALE)
                    || (self.eap_authenticated && now.duration_since(self.recovery_since) > STALE)
                    || now.duration_since(self.recovery_since) > UNHEALTHY_LIMIT),
            monitoring_unavailable: snapshot.is_none(),
            stable: fresh_health
                && self.state == LinkState::Online
                && self
                    .last_health
                    .zip(self.healthy_since)
                    .is_some_and(|(latest, start)| latest.duration_since(start) >= STABLE),
            authenticated: self.eap_authenticated,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_grace_requires_a_poll_gap_strictly_greater_than_thirty_seconds() {
        let t = Instant::now();
        for gap in [30u64, 31] {
            let mut monitor = HealthMonitor::new(t);
            let mut snapshot = SessionSnapshot {
                id: 1,
                sequence: 1,
                status: SessionStatus::Starting,
                last_activity: None,
                last_health: None,
                healthy_since: None,
                recovery_since: t,
                authenticated: false,
                outcome: None,
            };
            snapshot.record(SessionStatus::Authenticated, t);
            snapshot.record(SessionStatus::Healthy, t);
            monitor.observe_snapshot(t, Some(&snapshot));
            let boundary = if gap == 31 { 211 } else { 180 };
            for second in gap..=212 {
                let decision =
                    monitor.observe_snapshot(t + Duration::from_secs(second), Some(&snapshot));
                assert_eq!(
                    decision.restart_stalled,
                    second > boundary,
                    "gap={gap} second={second}"
                );
                assert!(!decision.stable);
            }
        }
    }

    #[test]
    fn scheduled_wait_explicitly_ends_and_restores_stall_detection() {
        let t = Instant::now();
        let mut monitor = HealthMonitor::new(t);
        let mut snapshot = SessionSnapshot {
            id: 1,
            sequence: 1,
            status: SessionStatus::Starting,
            last_activity: None,
            last_health: None,
            healthy_since: None,
            recovery_since: t,
            authenticated: false,
            outcome: None,
        };
        snapshot.record(SessionStatus::Authenticated, t);
        snapshot.record(SessionStatus::ScheduledWait, t);
        assert_eq!(
            monitor.observe_snapshot(t, Some(&snapshot)).state,
            LinkState::Waiting
        );
        for second in (2..=3600).step_by(2) {
            assert!(
                !monitor
                    .observe_snapshot(t + Duration::from_secs(second), Some(&snapshot))
                    .restart_stalled
            );
        }
        snapshot.sequence += 1;
        snapshot.record(SessionStatus::Authenticating, t + Duration::from_secs(3600));
        for delay in (0..=182).step_by(2) {
            let decision =
                monitor.observe_snapshot(t + Duration::from_secs(3600 + delay), Some(&snapshot));
            assert_eq!(decision.state, LinkState::Degraded);
            assert_eq!(decision.restart_stalled, delay > 180);
        }
    }
    #[test]
    fn repeated_and_out_of_order_snapshots_cannot_restore_health() {
        let now = Instant::now();
        let mut m = HealthMonitor::new(now);
        let mut snapshot = SessionSnapshot {
            id: 10,
            sequence: 1,
            status: SessionStatus::Starting,
            last_activity: None,
            last_health: None,
            healthy_since: None,
            recovery_since: now,
            authenticated: false,
            outcome: None,
        };
        snapshot.record(SessionStatus::Authenticated, now);
        snapshot.record(SessionStatus::Healthy, now);
        let old = snapshot.clone();
        assert_eq!(
            m.observe_snapshot(now, Some(&snapshot)).state,
            LinkState::Online
        );
        snapshot.sequence += 1;
        snapshot.record(SessionStatus::Recovering, now + Duration::from_secs(2));
        assert_eq!(
            m.observe_snapshot(now + Duration::from_secs(2), Some(&snapshot))
                .state,
            LinkState::Degraded
        );
        assert_eq!(
            m.observe_snapshot(now + Duration::from_secs(4), Some(&old))
                .state,
            LinkState::Degraded
        );
        let mut foreign = old;
        foreign.id = 9;
        foreign.sequence = 100;
        assert_eq!(
            m.observe_snapshot(now + Duration::from_secs(6), Some(&foreign))
                .state,
            LinkState::Degraded
        );
    }
    fn observe(m: &mut HealthMonitor, t: Instant, event: Option<SessionStatus>) -> HealthDecision {
        // Produce the same cumulative fields as the protocol snapshot, using a synthetic clock.
        let mut s = SessionSnapshot {
            id: 1,
            sequence: m.last_sequence.map_or(0, |n| n + 1),
            status: match m.state {
                LinkState::Online => SessionStatus::Healthy,
                LinkState::Degraded => SessionStatus::Recovering,
                LinkState::Waiting => SessionStatus::ScheduledWait,
                _ => SessionStatus::Authenticating,
            },
            last_activity: m.observed_activity.then_some(m.last_activity),
            last_health: m.last_health,
            healthy_since: m.healthy_since,
            recovery_since: m.recovery_since,
            authenticated: m.eap_authenticated,
            outcome: None,
        };
        if let Some(event) = event {
            // These timing scenarios model an already authenticated session
            // when the first observation is a completed UDP heartbeat.
            if event == SessionStatus::Healthy && !s.authenticated {
                s.record(SessionStatus::Authenticated, t);
            }
            s.record(event, t);
        }
        m.observe_snapshot(t, Some(&s))
    }
    #[test]
    fn receive_and_success_wait_failures_require_udp_recovery_evidence() {
        for error in [
            Some(SessionStatus::Recovering),
            Some(SessionStatus::Recovering),
        ] {
            let t = Instant::now();
            let mut m = HealthMonitor::new(t);
            observe(&mut m, t, Some(SessionStatus::Healthy));
            let failed = observe(&mut m, t + Duration::from_secs(2), error);
            assert_eq!(failed.state, LinkState::Degraded);
            assert!(!failed.restart_stalled && !failed.stable);
            let eap_only = observe(
                &mut m,
                t + Duration::from_secs(4),
                Some(SessionStatus::Authenticated),
            );
            assert_eq!(eap_only.state, LinkState::Degraded);
            let recovered = observe(
                &mut m,
                t + Duration::from_secs(6),
                Some(SessionStatus::Healthy),
            );
            assert_eq!(recovered.state, LinkState::Online);
            assert!(!recovered.restart_stalled && !recovered.stable);
            for second in (18..=126).step_by(12) {
                let d = observe(
                    &mut m,
                    t + Duration::from_secs(second),
                    Some(SessionStatus::Healthy),
                );
                assert!(!d.restart_stalled);
                assert_eq!(d.stable, second >= 126);
            }
        }
    }

    #[test]
    fn repeated_errors_and_empty_startup_have_bounded_recovery() {
        let t = Instant::now();
        for repeated_error in [false, true] {
            let mut m = HealthMonitor::new(t);
            for seconds in (0..=602).step_by(2) {
                let line = if repeated_error && seconds % 14 == 0 {
                    Some(SessionStatus::Recovering)
                } else {
                    None
                };
                let d = observe(&mut m, t + Duration::from_secs(seconds), line);
                assert_eq!(d.restart_stalled, seconds > 600);
            }
        }
    }
    #[test]
    fn unreadable_logs_diagnosed_without_restart_and_return_gets_grace() {
        let t = Instant::now();
        let mut m = HealthMonitor::new(t);
        for seconds in (0..7200).step_by(2) {
            let d = m.observe_snapshot(t + Duration::from_secs(seconds), None);
            assert!(d.monitoring_unavailable);
            assert!(!d.restart_stalled);
        }
        let d = observe(&mut m, t + Duration::from_secs(7200), None);
        assert!(!d.monitoring_unavailable && !d.restart_stalled);
    }

    #[test]
    fn continuous_heartbeats_for_six_hours_never_restart() {
        let t = Instant::now();
        let mut m = HealthMonitor::new(t);
        for s in (0..21600).step_by(2) {
            let d = observe(
                &mut m,
                t + Duration::from_secs(s),
                if s % 12 == 0 {
                    Some(SessionStatus::Healthy)
                } else {
                    None
                },
            );
            assert!(
                !d.restart_stalled,
                "healthy core must survive beyond three minutes"
            );
            assert_eq!(d.state, LinkState::Online);
        }
    }
    #[test]
    fn unchanged_log_does_not_renew_health_or_mask_a_real_stall() {
        let t = Instant::now();
        let mut m = HealthMonitor::new(t);
        observe(&mut m, t, Some(SessionStatus::Healthy));
        for s in (2..=182).step_by(2) {
            let d = observe(&mut m, t + Duration::from_secs(s), None);
            assert_eq!(d.restart_stalled, s > 180);
            assert!(
                !d.stable,
                "one old heartbeat cannot establish sustained health"
            );
        }
    }
    #[test]
    fn core_retries_are_not_interrupted_while_udp_heartbeats_continue() {
        let t = Instant::now();
        let mut m = HealthMonitor::new(t);
        observe(&mut m, t, Some(SessionStatus::Healthy));
        assert_eq!(
            observe(&mut m, t + Duration::from_secs(2), None).state,
            LinkState::Online
        );
        for s in (4..600).step_by(2) {
            let d = observe(
                &mut m,
                t + Duration::from_secs(s),
                if s % 12 == 0 {
                    Some(SessionStatus::Healthy)
                } else if s % 10 == 0 {
                    Some(SessionStatus::Recovering)
                } else {
                    None
                },
            );
            assert!(!d.restart_stalled);
        }
        let d = observe(
            &mut m,
            t + Duration::from_secs(600),
            Some(SessionStatus::Healthy),
        );
        assert_eq!(d.state, LinkState::Online);
        assert!(!d.stable);
    }
    #[test]
    fn eap_heartbeats_cannot_hide_udp_waiting_for_a_success_that_never_arrives() {
        let t = Instant::now();
        let mut m = HealthMonitor::new(t);
        assert_eq!(
            observe(&mut m, t, Some(SessionStatus::Authenticated)).state,
            LinkState::Connecting
        );
        observe(
            &mut m,
            t + Duration::from_secs(20),
            Some(SessionStatus::Recovering),
        );
        observe(
            &mut m,
            t + Duration::from_secs(30),
            Some(SessionStatus::Recovering),
        );
        observe(&mut m, t + Duration::from_secs(45), None);
        for s in (46..=182).step_by(2) {
            let d = observe(
                &mut m,
                t + Duration::from_secs(s),
                if s % 60 == 0 {
                    Some(SessionStatus::Authenticated)
                } else {
                    None
                },
            );
            assert_ne!(d.state, LinkState::Online);
            assert!(!d.stable);
            assert_eq!(d.restart_stalled, s > 180);
        }
    }
    #[test]
    fn eap_heartbeats_cannot_hide_lost_udp_heartbeats_after_resume() {
        let t = Instant::now();
        let mut m = HealthMonitor::new(t);
        observe(&mut m, t, Some(SessionStatus::Healthy));
        assert!(!observe(&mut m, t + Duration::from_secs(3600), None).restart_stalled);
        for s in (3602..=3782).step_by(2) {
            let d = observe(
                &mut m,
                t + Duration::from_secs(s),
                if s % 60 == 0 {
                    Some(SessionStatus::Authenticated)
                } else {
                    None
                },
            );
            assert_eq!(d.restart_stalled, s > 3780);
        }
    }
    #[test]
    fn scheduled_wait_survives_the_night_without_respawn() {
        let t = Instant::now();
        let mut m = HealthMonitor::new(t);
        observe(&mut m, t, Some(SessionStatus::ScheduledWait));
        for s in (2..28800).step_by(2) {
            let d = observe(&mut m, t + Duration::from_secs(s), None);
            assert!(!d.restart_stalled);
            assert_eq!(d.state, LinkState::Waiting);
        }
        observe(
            &mut m,
            t + Duration::from_secs(28800),
            Some(SessionStatus::Authenticating),
        );
        assert_eq!(
            observe(
                &mut m,
                t + Duration::from_secs(28802),
                Some(SessionStatus::Healthy)
            )
            .state,
            LinkState::Online
        );
    }
    #[test]
    fn sleep_and_log_read_failure_grant_recovery_time() {
        let t = Instant::now();
        let mut m = HealthMonitor::new(t);
        observe(&mut m, t, Some(SessionStatus::Healthy));
        assert!(!observe(&mut m, t + Duration::from_secs(3600), None).restart_stalled);
        for s in (3602..4000).step_by(2) {
            assert!(
                !m.observe_snapshot(t + Duration::from_secs(s), None)
                    .restart_stalled
            );
        }
        assert!(!observe(&mut m, t + Duration::from_secs(4000), None).restart_stalled);
    }
    #[test]
    fn unhealthy_intervals_break_stable_health_streak() {
        let t = Instant::now();
        let mut m = HealthMonitor::new(t);
        for s in (0..120).step_by(2) {
            observe(
                &mut m,
                t + Duration::from_secs(s),
                Some(SessionStatus::Healthy),
            );
        }
        assert!(
            !observe(
                &mut m,
                t + Duration::from_secs(120),
                Some(SessionStatus::Recovering)
            )
            .stable
        );
        assert!(
            !observe(
                &mut m,
                t + Duration::from_secs(122),
                Some(SessionStatus::Healthy)
            )
            .stable
        );
        for s in (124..=242).step_by(2) {
            let d = observe(
                &mut m,
                t + Duration::from_secs(s),
                Some(SessionStatus::Healthy),
            );
            assert_eq!(d.stable, s == 242);
        }
    }

    #[test]
    fn eap_success_displays_connected_but_does_not_count_as_udp_health() {
        let t = Instant::now();
        let mut m = HealthMonitor::new(t);
        let pending = observe(&mut m, t, None);
        assert!(!pending.authenticated);
        assert_eq!(status_view(&pending).title, "正在连接");
        assert_eq!(status_view(&pending).state, LinkState::Connecting);

        let d = observe(&mut m, t, Some(SessionStatus::Authenticated));
        assert_eq!(d.state, LinkState::Connecting);
        assert!(d.authenticated);
        let view = status_view(&d);
        assert_eq!(view.state, LinkState::Online);
        assert_eq!(view.title, "已连接");
        assert_eq!(view.detail, "校园网已认证，正在维持连接");

        for seconds in (2..=182).step_by(2) {
            let line = if seconds % 60 == 0 {
                Some(SessionStatus::Authenticated)
            } else {
                None
            };
            let d = observe(&mut m, t + Duration::from_secs(seconds), line);
            assert_eq!(d.state, LinkState::Connecting);
            assert!(d.authenticated);
            assert_eq!(status_view(&d).title, "已连接");
            assert_eq!(d.restart_stalled, seconds > 180);
        }
    }

    #[test]
    fn displayed_connection_yields_to_udp_completion_waiting_and_recovery() {
        let t = Instant::now();
        let mut m = HealthMonitor::new(t);
        let online = observe(&mut m, t, Some(SessionStatus::Healthy));
        assert_eq!(online.state, LinkState::Online);
        assert_eq!(status_view(&online).detail, "校园网认证成功");

        let mut waiting = HealthMonitor::new(t);
        observe(&mut waiting, t, Some(SessionStatus::Authenticated));
        let banned = observe(
            &mut waiting,
            t + Duration::from_secs(2),
            Some(SessionStatus::ScheduledWait),
        );
        assert_eq!(status_view(&banned).title, "等待开放");
        assert_eq!(status_view(&banned).state, LinkState::Waiting);

        let mut broken = HealthMonitor::new(t);
        observe(&mut broken, t, Some(SessionStatus::Authenticated));
        let failed = observe(
            &mut broken,
            t + Duration::from_secs(2),
            Some(SessionStatus::Recovering),
        );
        assert_eq!(status_view(&failed).title, "正在恢复");
        assert_eq!(status_view(&failed).state, LinkState::Degraded);
    }
}

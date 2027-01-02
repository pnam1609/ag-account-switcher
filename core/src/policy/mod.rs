//! Failover account selection policy with anti-oscillation hysteresis.

use crate::domain::{fraction_to_pct, is_claude_pool_signature, AccountProfile, QuotaSnapshot};
use crate::protocol::FallbackRecommendation;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MonitoredQuotaPool {
    Combined,
    GeminiPool,
    ClaudePool,
    NamedModel(String),
}

impl MonitoredQuotaPool {
    pub fn from_arg(raw: Option<&str>) -> Self {
        let cleaned = raw.unwrap_or("any").trim();
        let lower = cleaned.to_ascii_lowercase();
        match lower.as_str() {
            "" | "any" => Self::Combined,
            "gemini" => Self::GeminiPool,
            "claude" | "3p" => Self::ClaudePool,
            _ => {
                let needle = lower.strip_prefix("model:").unwrap_or(&lower).trim();
                if needle.is_empty() {
                    Self::Combined
                } else {
                    Self::NamedModel(needle.to_string())
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct CandidateRank {
    primary_5h: i32,
    reserve_7d: i32,
    secondary_5h: i32,
    plan_rank: i32,
}

fn extract_pool_windows(
    snapshot: &QuotaSnapshot,
    claude_family: bool,
) -> (Option<i32>, Option<i32>) {
    let mut short_win: Option<i32> = None;
    let mut long_win: Option<i32> = None;

    for grp in &snapshot.groups {
        if grp.belongs_to_claude_pool() != claude_family {
            continue;
        }
        for b in &grp.buckets {
            let pct = fraction_to_pct(b.remaining_fraction);
            let descriptor = format!("{} {}", b.window, b.bucket_id).to_ascii_lowercase();
            if descriptor.contains("week") || descriptor.contains("7d") {
                long_win = Some(long_win.map_or(pct, |c| c.min(pct)));
            } else {
                short_win = Some(short_win.map_or(pct, |c| c.min(pct)));
            }
        }
    }

    if short_win.is_none() {
        let (c_fb, g_fb) = snapshot.summary_percentages();
        short_win = if claude_family { c_fb } else { g_fb };
    }
    (short_win, long_win)
}

pub(crate) fn plan_tier_priority(tier: Option<&str>, tier_id: Option<&str>) -> i32 {
    let lower = format!(
        "{} {}",
        tier_id.unwrap_or_default(),
        tier.unwrap_or_default()
    )
    .to_ascii_lowercase();
    if crate::domain::contains_standalone_token(&lower, "ultra") {
        40
    } else if lower.contains("enterprise")
        || lower.contains("workspace")
        || crate::domain::contains_standalone_token(&lower, "team")
    {
        30
    } else if crate::domain::contains_standalone_token(&lower, "pro") {
        20
    } else if crate::domain::contains_standalone_token(&lower, "plus") {
        10
    } else {
        0
    }
}

fn score_profile_for_pool(
    profile: &AccountProfile,
    pool: &MonitoredQuotaPool,
) -> Option<CandidateRank> {
    if profile.disabled || profile.banned || profile.validation_blocked {
        return None;
    }
    let snap = profile.quota.as_ref()?;
    if snap.is_forbidden {
        return None;
    }

    let (gem_5h, gem_7d) = extract_pool_windows(snap, false);
    let (cla_5h, cla_7d) = extract_pool_windows(snap, true);
    let plan_rank = plan_tier_priority(
        snap.subscription_tier.as_deref(),
        snap.subscription_tier_id.as_deref(),
    );

    match pool {
        MonitoredQuotaPool::GeminiPool => Some(CandidateRank {
            primary_5h: gem_5h?,
            reserve_7d: gem_7d.unwrap_or(100),
            secondary_5h: cla_5h.unwrap_or(0),
            plan_rank,
        }),
        MonitoredQuotaPool::ClaudePool => Some(CandidateRank {
            primary_5h: cla_5h?,
            reserve_7d: cla_7d.unwrap_or(100),
            secondary_5h: gem_5h.unwrap_or(0),
            plan_rank,
        }),
        MonitoredQuotaPool::Combined => {
            let primary_5h = match (gem_5h, cla_5h) {
                (Some(a), Some(b)) => a.min(b),
                (Some(a), None) => a,
                (None, Some(b)) => b,
                (None, None) => return None,
            };
            let reserve_7d = match (gem_7d, cla_7d) {
                (Some(a), Some(b)) => a.min(b),
                (Some(a), None) => a,
                (None, Some(b)) => b,
                (None, None) => 100,
            };
            Some(CandidateRank {
                primary_5h,
                reserve_7d,
                secondary_5h: gem_5h.unwrap_or(0).max(cla_5h.unwrap_or(0)),
                plan_rank,
            })
        }
        MonitoredQuotaPool::NamedModel(needle) => {
            let entry = snap.models.iter().find(|m| {
                m.model_id.to_ascii_lowercase().contains(needle)
                    || m.display_name
                        .as_deref()
                        .unwrap_or_default()
                        .to_ascii_lowercase()
                        .contains(needle)
            })?;
            let sig = format!(
                "{} {}",
                entry.model_id,
                entry.display_name.as_deref().unwrap_or_default()
            );
            let is_claude_family = is_claude_pool_signature(&sig);
            let (reserve_7d, secondary_5h) = if is_claude_family {
                (cla_7d.unwrap_or(100), gem_5h.unwrap_or(0))
            } else {
                (gem_7d.unwrap_or(100), cla_5h.unwrap_or(0))
            };
            Some(CandidateRank {
                primary_5h: entry.remaining_pct,
                reserve_7d,
                secondary_5h,
                plan_rank,
            })
        }
    }
}

/// Recommend whether to rotate away from `active_id` when remaining quota drops to `<= threshold`.
pub fn select_failover_candidate(
    profiles: &[AccountProfile],
    active_id: Option<&str>,
    pool: &MonitoredQuotaPool,
    threshold: i32,
    min_gain: i32,
) -> FallbackRecommendation {
    select_failover_candidate_with_live_pct(profiles, active_id, pool, threshold, min_gain, None)
}

/// Recommend whether to rotate away from `active_id`, optionally overriding the active account's
/// monitored `5h` percentage with fresher live Hub telemetry (`0..=100`).
pub fn select_failover_candidate_with_live_pct(
    profiles: &[AccountProfile],
    active_id: Option<&str>,
    pool: &MonitoredQuotaPool,
    threshold: i32,
    min_gain: i32,
    live_active_pct: Option<i32>,
) -> FallbackRecommendation {
    let threshold = threshold.clamp(0, 99);
    let min_gain = min_gain.clamp(1, 100);
    let active_prof = active_id.and_then(|id| profiles.iter().find(|p| p.id == id));
    let active_rank = active_prof.and_then(|p| score_profile_for_pool(p, pool));
    let clamped_live = live_active_pct.map(|pct| pct.clamp(0, 100));
    let active_pct = clamped_live.or_else(|| active_rank.map(|r| r.primary_5h));

    let active_unhealthy = active_prof.is_some_and(|p| {
        p.disabled
            || p.banned
            || p.validation_blocked
            || p.quota.as_ref().is_some_and(|q| q.is_forbidden)
    });

    if let Some(cur) = active_pct {
        if !active_unhealthy && cur > threshold {
            return FallbackRecommendation {
                should_switch: false,
                active_pct: Some(cur),
                candidate_id: None,
                candidate_email: None,
                candidate_pct: None,
                reason: format!("Active quota ({}%) is above {}% threshold.", cur, threshold),
            };
        }
    } else if active_id.is_some() && !active_unhealthy {
        return FallbackRecommendation {
            should_switch: false,
            active_pct: None,
            candidate_id: None,
            candidate_email: None,
            candidate_pct: None,
            reason: "Active account has no quota snapshot yet.".to_string(),
        };
    }

    let floor_required = if active_unhealthy {
        threshold.saturating_add(1)
    } else {
        active_pct
            .unwrap_or(0)
            .saturating_add(min_gain.max(1))
            .max(threshold.saturating_add(1))
    };

    let best = profiles
        .iter()
        .filter(|p| active_id != Some(p.id.as_str()))
        .filter_map(|p| score_profile_for_pool(p, pool).map(|rank| (p, rank)))
        .filter(|(_, rank)| rank.primary_5h >= floor_required && rank.reserve_7d > 0)
        .max_by(|(pa, ra), (pb, rb)| {
            ra.cmp(rb)
                .then_with(|| {
                    pb.email
                        .to_ascii_lowercase()
                        .cmp(&pa.email.to_ascii_lowercase())
                })
                .then_with(|| pb.id.cmp(&pa.id))
        });

    match best {
        Some((winner, rank)) => FallbackRecommendation {
            should_switch: true,
            active_pct,
            candidate_id: Some(winner.id.clone()),
            candidate_email: Some(winner.email.clone()),
            candidate_pct: Some(rank.primary_5h),
            reason: format!(
                "Selected standby account {} at {}% remaining quota.",
                winner.email, rank.primary_5h
            ),
        },
        None => FallbackRecommendation {
            should_switch: false,
            active_pct,
            candidate_id: None,
            candidate_email: None,
            candidate_pct: None,
            reason: format!(
                "No standby account meets minimum {}% failover requirement.",
                floor_required
            ),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{GrantTrack, OAuthGrant, QuotaBucket, QuotaGroup};
    use std::collections::BTreeMap;

    fn mock_profile(id: &str, email: &str, pct: f64) -> AccountProfile {
        let mut grants = BTreeMap::new();
        grants.insert(
            GrantTrack::Unified,
            OAuthGrant {
                access_token: "a".into(),
                refresh_token: format!("1//rt_{}", id),
                expires_in: 3600,
                expires_at: 1_900_000_000,
                token_type: "Bearer".into(),
                id_token: None,
            },
        );
        AccountProfile {
            id: id.into(),
            email: email.into(),
            display_name: None,
            project_id: None,
            tier_checked_at: None,
            tier_id_checked: false,
            preferred_track: GrantTrack::Unified,
            grants,
            telemetry: None,
            quota: Some(QuotaSnapshot {
                groups: vec![QuotaGroup {
                    display_name: "Gemini".into(),
                    buckets: vec![QuotaBucket {
                        bucket_id: "5h".into(),
                        window: "5h".into(),
                        remaining_fraction: pct,
                        reset_time: None,
                        display_name: None,
                    }],
                }],
                models: vec![],
                subscription_tier: Some("Pro".into()),
                subscription_tier_id: None,
                last_updated: 1_700_000_000,
                is_forbidden: false,
                forbidden_reason: None,
            }),
            disabled: false,
            banned: false,
            validation_blocked: false,
            validation_url: None,
            appeal_url: None,
            created_at: 1,
            last_used: 1,
        }
    }

    #[test]
    fn failover_selector_enforces_threshold_and_hysteresis() {
        let list = vec![
            mock_profile("a1", "low@example.com", 0.04),
            mock_profile("a2", "mid@example.com", 0.10),
            mock_profile("a3", "high@example.com", 0.85),
        ];
        let rec =
            select_failover_candidate(&list, Some("a1"), &MonitoredQuotaPool::Combined, 5, 10);
        assert!(rec.should_switch);
        assert_eq!(rec.candidate_id.as_deref(), Some("a3"));
        assert_eq!(rec.candidate_pct, Some(85));
    }
}

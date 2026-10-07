//! `PlayMode` — the pluggable in-game strategy axis for the goldfish pilot, the
//! gameplay analogue of [`super::mull::MullMode`] (which only governs the opening hand).
//!
//! The modes form a spectrum ordered by **how much send speed the pilot will trade for a
//! *protected* send** — a send it also holds usable protection for (a castable Force/Daze
//! to win the counter-war). All modes except `Unprotected` fight the counter-war reactively
//! when a counter is already in hand (that's free); they differ in whether they will *slow
//! down* — spend turns/digs — to *assemble* protection before sending.

/// How the pilot plays toward the send. Ordered fastest → safest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayMode {
    /// Send as fast as possible; never interact — no reaction, no protection. The dumb
    /// baseline, kept to isolate the value of the interaction the other modes use.
    Unprotected,
    /// Dig for the kill ASAP and send the instant it's ready, but **opportunistically**
    /// protect it — win the counter-war when a counter is already in hand — as long as that
    /// costs zero send speed. Never waits to assemble protection.
    Asap,
    /// Use the solver to aim for a *protected send* (payoff + held usable protection), but
    /// weigh how likely protection is to assemble against the tempo it costs, then decide
    /// whether to sculpt to the protected send or just send naked now.
    ProtectionOptimizing,
    /// Act as if the opponent definitely holds interaction: never send naked — always
    /// sculpt to a protected send, however long it takes.
    OnlyProtected,
}

impl Default for PlayMode {
    fn default() -> Self {
        PlayMode::Unprotected
    }
}

impl PlayMode {
    /// Parse a CLI/web string; unknown → the default ([`PlayMode::Unprotected`]).
    pub fn from_str_or_default(s: &str) -> PlayMode {
        match s.trim().to_ascii_lowercase().as_str() {
            "asap" | "fast" | "opportunistic" => PlayMode::Asap,
            "protect" | "protection" | "protection-optimizing" | "protectionoptimizing"
            | "optimizing" | "opt" => PlayMode::ProtectionOptimizing,
            "only" | "only-protected" | "onlyprotected" | "protected" | "safe" => {
                PlayMode::OnlyProtected
            }
            _ => PlayMode::Unprotected,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PlayMode::Unprotected => "unprotected",
            PlayMode::Asap => "asap",
            PlayMode::ProtectionOptimizing => "protection-optimizing",
            PlayMode::OnlyProtected => "only-protected",
        }
    }

    /// Whether this mode fights the counter-war on the opponent's turn (protects a send it
    /// can protect for free). Everything except `Unprotected` does.
    pub fn wants_protection(self) -> bool {
        !matches!(self, PlayMode::Unprotected)
    }

    /// Whether this mode will *slow down* — spend turns/digs — to ASSEMBLE protection
    /// before sending (aims at the protected-send solver target). `Unprotected`/`Asap` never
    /// do; they send the instant the (naked) send is ready.
    pub fn aims_for_protection(self) -> bool {
        matches!(self, PlayMode::ProtectionOptimizing | PlayMode::OnlyProtected)
    }

    /// Whether this mode HARD-REFUSES a naked send (only [`PlayMode::OnlyProtected`]): it
    /// waits for a protected send no matter how unlikely / slow.
    pub fn requires_protection(self) -> bool {
        matches!(self, PlayMode::OnlyProtected)
    }
}

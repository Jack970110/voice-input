use crate::types::{ActivationMode, HotkeyEdge, HotkeyPurpose};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivationState {
    Idle,
    Pressed { started_at_ms: u64, purpose: HotkeyPurpose },
    Locked { started_at_ms: u64, purpose: HotkeyPurpose },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivationAction {
    None,
    Start { purpose: HotkeyPurpose, locked: bool },
    Lock,
    StopWithTail { extra_recording_ms: u64 },
    Cancel,
}

#[derive(Debug, Clone)]
pub struct ActivationMachine {
    mode: ActivationMode,
    hold_threshold_ms: u64,
    extra_recording_ms: u64,
    state: ActivationState,
}

impl ActivationMachine {
    pub fn new(mode: ActivationMode, hold_threshold_ms: u64, extra_recording_ms: u64) -> Self {
        Self {
            mode,
            hold_threshold_ms,
            extra_recording_ms,
            state: ActivationState::Idle,
        }
    }

    pub fn state(&self) -> ActivationState {
        self.state
    }

    pub fn update_config(
        &mut self,
        mode: ActivationMode,
        hold_threshold_ms: u64,
        extra_recording_ms: u64,
    ) {
        self.mode = mode;
        self.hold_threshold_ms = hold_threshold_ms;
        self.extra_recording_ms = extra_recording_ms;
    }

    pub fn reset(&mut self) {
        self.state = ActivationState::Idle;
    }

    pub fn on_edge(&mut self, edge: HotkeyEdge) -> ActivationAction {
        if edge.purpose == HotkeyPurpose::Cancel && edge.pressed {
            self.state = ActivationState::Idle;
            return ActivationAction::Cancel;
        }

        // Single-modifier chord protection: another key pressed while holding hotkey aborts dictation.
        if edge.chorded {
            return match self.state {
                ActivationState::Pressed { .. } => {
                    self.state = ActivationState::Idle;
                    ActivationAction::Cancel
                }
                ActivationState::Idle | ActivationState::Locked { .. } => ActivationAction::None,
            };
        }

        match (self.state, edge.pressed) {
            (ActivationState::Idle, true) => {
                match self.mode {
                    ActivationMode::ToggleOnly => {
                        self.state = ActivationState::Locked {
                            started_at_ms: edge.at_ms,
                            purpose: edge.purpose,
                        };
                        ActivationAction::Start {
                            purpose: edge.purpose,
                            locked: true,
                        }
                    }
                    ActivationMode::HoldOnly | ActivationMode::HoldOrToggle => {
                        self.state = ActivationState::Pressed {
                            started_at_ms: edge.at_ms,
                            purpose: edge.purpose,
                        };
                        ActivationAction::Start {
                            purpose: edge.purpose,
                            locked: false,
                        }
                    }
                }
            }
            (ActivationState::Pressed { started_at_ms, purpose }, false) => {
                let held_ms = edge.at_ms.saturating_sub(started_at_ms);
                if self.mode == ActivationMode::HoldOrToggle && held_ms < self.hold_threshold_ms {
                    self.state = ActivationState::Locked {
                        started_at_ms,
                        purpose,
                    };
                    ActivationAction::Lock
                } else {
                    self.state = ActivationState::Idle;
                    ActivationAction::StopWithTail {
                        extra_recording_ms: self.extra_recording_ms,
                    }
                }
            }
            (ActivationState::Locked { .. }, true) => {
                self.state = ActivationState::Idle;
                ActivationAction::StopWithTail {
                    extra_recording_ms: self.extra_recording_ms,
                }
            }
            _ => ActivationAction::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(pressed: bool, at_ms: u64) -> HotkeyEdge {
        HotkeyEdge {
            pressed,
            at_ms,
            purpose: HotkeyPurpose::Dictate,
            chorded: false,
        }
    }

    #[test]
    fn hold_or_toggle_short_tap_locks_and_second_press_stops() {
        let mut sm = ActivationMachine::new(ActivationMode::HoldOrToggle, 300, 150);

        assert_eq!(
            sm.on_edge(edge(true, 1_000)),
            ActivationAction::Start {
                purpose: HotkeyPurpose::Dictate,
                locked: false,
            }
        );
        assert_eq!(sm.on_edge(edge(false, 1_180)), ActivationAction::Lock);
        assert_eq!(
            sm.on_edge(edge(true, 3_200)),
            ActivationAction::StopWithTail {
                extra_recording_ms: 150,
            }
        );
        assert_eq!(sm.state(), ActivationState::Idle);
    }

    #[test]
    fn hold_or_toggle_long_hold_stops_on_release() {
        let mut sm = ActivationMachine::new(ActivationMode::HoldOrToggle, 300, 150);

        sm.on_edge(edge(true, 1_000));
        assert_eq!(
            sm.on_edge(edge(false, 1_650)),
            ActivationAction::StopWithTail {
                extra_recording_ms: 150,
            }
        );
        assert_eq!(sm.state(), ActivationState::Idle);
    }

    #[test]
    fn chord_while_holding_cancels_immediately() {
        let mut sm = ActivationMachine::new(ActivationMode::HoldOrToggle, 300, 150);

        sm.on_edge(edge(true, 1_000));
        let chord = HotkeyEdge {
            pressed: true,
            at_ms: 1_080,
            purpose: HotkeyPurpose::Dictate,
            chorded: true,
        };
        assert_eq!(sm.on_edge(chord), ActivationAction::Cancel);
        assert_eq!(sm.state(), ActivationState::Idle);
    }
}

//! Per-tab state of the page events that wait for an answer from the UI.
use super::pending::Pending;
use chromiumoxide::cdp::browser_protocol::dom::BackendNodeId;

pub(crate) struct PageState {
    pub dialogs: Pending<()>,
    pub chooser: Pending<BackendNodeId>,
    pub agent: super::mcp_state::AgentState,
    /// Design Mode picks on this tab (`design_mode::embedded`).
    pub design: crate::design_mode::embedded::DesignState,
}

impl PageState {
    pub(crate) fn new(repo: Option<String>) -> Self {
        Self {
            dialogs: Pending::new("d"),
            chooser: Pending::new("f"),
            agent: super::mcp_state::AgentState::new(repo),
            design: Default::default(),
        }
    }
}

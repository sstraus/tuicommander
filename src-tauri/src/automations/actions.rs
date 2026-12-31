//! Shared definition actions for MCP and the HTTP/IPC adapters.

use super::{definitions::DefinitionStore, model::AutomationDefinition};
/// Stamp host provenance for both ordinary creates and generated retry-safe creates.
pub(super) fn create_saved(
    store: &DefinitionStore,
    mut definition: AutomationDefinition,
    creator_session: Option<&str>,
    idempotent: bool,
) -> Result<AutomationDefinition, String> {
    definition.created_by_session = creator_session.map(str::to_owned);
    if idempotent {
        store.create_idempotent(definition)
    } else {
        store.create_saved(definition)
    }
}

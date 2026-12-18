//! Repository-set cutover uses the existing bot document, not another scheduler.
use super::*;

fn canonical(path: &str) -> Result<String, BotError> {
    crate::progress::resolve_owning_project(Some(path))
        .map(|path| path.to_string_lossy().into_owned())
        .map_err(store_error)
}

pub(crate) fn registration_conflict(session: &str, project: Option<&str>) -> Result<(), String> {
    let path = crate::db::path(crate::db::TUIC_DB);
    if !path.exists() {
        return Ok(());
    }
    let project = project.map(|path| canonical(path).unwrap_or_else(|_| path.into()));
    for bot in list_at(&path, false).map_err(|error| format!("{error:?}"))? {
        if bot.definition.bot_type != BotType::Orchestrator
            || bot.coordination_repositories.is_empty()
            || bot.id == session
            || bot.definition.current_session_binding.as_deref() == Some(session)
        {
            continue;
        }
        if project
            .as_ref()
            .is_none_or(|project| bot.coordination_repositories.contains(project))
        {
            return Err(format!(
                "Repository coordination belongs to Orchestrator {} after cutover",
                bot.definition.name
            ));
        }
    }
    Ok(())
}

pub(crate) fn cutover_at(
    path: &Path,
    id: &str,
    mut repositories: Vec<String>,
    coordinators: &[(String, Option<String>)],
) -> Result<Bot, BotError> {
    repositories.sort();
    repositories.dedup();
    let mut conn = connect(path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    let mut bot = read(&tx, id)?;
    if bot.deleted_ms.is_some() || bot.definition.bot_type != BotType::Orchestrator {
        return Err(BotError::InvalidInput {
            error: "cutover requires the active Orchestrator bot".into(),
        });
    }
    if let Some((session, _)) = coordinators.iter().find(|(session, project)| {
        session != &bot.id
            && bot.definition.current_session_binding.as_deref() != Some(session.as_str())
            && !repositories.is_empty()
            && project
                .as_ref()
                .is_none_or(|project| repositories.contains(project))
    }) {
        return Err(BotError::InvalidInput {
            error: format!(
                "Coordinator {session} still owns this repository set; stop or unregister its coordinator role before cutover"
            ),
        });
    }
    bot.coordination_repositories = repositories;
    tx.execute(
        "UPDATE bots SET document_json=?2 WHERE id=?1",
        params![id, serde_json::to_string(&bot).map_err(store_error)?],
    )
    .map_err(store_error)?;
    tx.commit().map_err(store_error)?;
    Ok(bot)
}

pub(crate) fn cutover(
    state: &crate::AppState,
    id: &str,
    repositories: Vec<String>,
) -> Result<Bot, BotError> {
    let _guard = state.bots.coordination.lock();
    let registered = crate::config::load_repositories();
    let roots: Vec<String> = registered["repos"]
        .as_object()
        .into_iter()
        .flat_map(|repos| repos.keys())
        .filter_map(|path| canonical(path).ok())
        .collect();
    let repositories = repositories
        .iter()
        .map(|path| canonical(path))
        .collect::<Result<Vec<_>, _>>()?;
    if repositories.iter().any(|path| !roots.contains(path)) {
        return Err(BotError::InvalidInput {
            error: "cutover repositories must be registered".into(),
        });
    }
    let coordinators = state
        .peer_agents
        .iter()
        .filter(|peer| state.orchestrator_peers.contains(peer.key()))
        .map(|peer| {
            Ok((
                peer.key().clone(),
                peer.project
                    .as_deref()
                    .map(|path| canonical(path).unwrap_or_else(|_| path.into())),
            ))
        })
        .collect::<Result<Vec<_>, BotError>>()?;
    cutover_at(
        &crate::db::path(crate::db::TUIC_DB),
        id,
        repositories,
        &coordinators,
    )
}

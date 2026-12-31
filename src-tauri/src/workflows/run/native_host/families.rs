use super::*;
use crate::workflows::catalog::{HandlerRef, ReusableTarget};

impl NativeHost {
    pub(super) fn native(&self, descriptor: &ActivityDescriptor) -> bool {
        self.catalog.resolve_descriptor(descriptor).is_ok()
    }

    pub(super) fn family(
        &self,
        invocation: &NeutralInvocation,
        current: bool,
    ) -> Result<Option<native_config::FamilyBinding>, String> {
        if invocation.descriptor.target.is_some() {
            return Ok(None);
        }
        let installed = if current {
            let state = self
                .state
                .upgrade()
                .ok_or("native provider owner unavailable")?;
            native_config::InstalledFamilies::load(state.as_ref())?
        } else {
            self.installed
                .read()
                .get(&invocation.publication.project)
                .cloned()
                .ok_or("configured catalog snapshot unavailable")?
        };
        if installed
            .catalog
            .resolve_descriptor(&invocation.descriptor)
            .is_err()
        {
            return Err("activity differs from current installed configuration".into());
        }
        installed
            .bindings
            .get(&invocation.descriptor.handler)
            .cloned()
            .map(Some)
            .ok_or("installed family unavailable".into())
    }

    /// Whether a permission covers this step and no question is open for it. A question
    /// is part of the effect, so a permission that starts later must not remove it: the
    /// answer would belong to another effect and the step would never start.
    pub(super) fn unasked(
        bound: &NativeBinding,
        invocation: &NeutralInvocation,
    ) -> Result<bool, String> {
        let asked = bound
            .store
            .neutral_execution(&invocation.fence.run)?
            .effect_for(&invocation.fence)
            .is_some_and(|effect| {
                effect.invocation == *invocation && effect.preparation.approval.is_some()
            });
        Ok(!asked && bound.context.standing_covered(&bound.store, invocation)?)
    }

    pub(super) fn connector(
        &self,
        invocation: &NeutralInvocation,
        caller: Option<NativeContext>,
        current: bool,
    ) -> Result<native_connectors::ConnectorAdapter, String> {
        let bound = self.bindings.lock().get(&invocation.fence.run).cloned();
        let standing = match bound {
            Some(bound) if Self::unasked(&bound, invocation)? => {
                let invocation = invocation.clone();
                let read: Arc<super::super::neutral_github_review::GitHubAuthority> =
                    Arc::new(move || {
                        if bound
                            .context
                            .record_standing_authority(&bound.store, &invocation)?
                        {
                            Ok(())
                        } else {
                            Err("the permission for this write was withdrawn".into())
                        }
                    });
                Some(read)
            }
            _ => None,
        };
        native_connectors::ConnectorAdapter::new(
            self.state
                .upgrade()
                .ok_or("native provider owner unavailable")?,
            &invocation.descriptor,
            self.family(invocation, current)?,
            caller,
            if standing.is_some() {
                None
            } else {
                Some(self.question(invocation)?)
            },
            standing,
        )
    }

    pub(super) fn question(
        &self,
        invocation: &NeutralInvocation,
    ) -> Result<EffectQuestion, String> {
        let bound = self.bindings.lock().get(&invocation.fence.run).cloned();
        let deadline_ms = match bound {
            Some(bound) => {
                let snapshot = bound.store.neutral_execution(&invocation.fence.run)?;
                if let Some(question) = snapshot
                    .effect_for(&invocation.fence)
                    .and_then(|effect| effect.preparation.approval.as_ref())
                {
                    question.deadline_ms
                } else if invocation.descriptor.handler.name == "host.approval" {
                    invocation
                        .instance
                        .config
                        .get("timeout_ms")
                        .and_then(Value::as_u64)
                        .map(|ms| {
                            super::super::neutral_execution::checked_deadline(
                                super::super::store::now_ms(),
                                ms,
                            )
                        })
                        .transpose()?
                        .unwrap_or(snapshot.deadline_ms)
                        .min(snapshot.deadline_ms)
                } else {
                    snapshot.deadline_ms
                }
            }
            None => i64::MAX,
        };
        Ok(EffectQuestion {
            revision: 1,
            title: format!(
                "Run exact {} operation?",
                invocation.descriptor.handler.name
            ),
            deadline_ms,
        })
    }

    /// The socket the IPC server actually bound, including collision fallbacks.
    /// Recomputing it from config could name another instance's socket.
    pub(super) fn instance_socket(&self) -> Option<std::path::PathBuf> {
        #[cfg(unix)]
        {
            let state = self.state.upgrade()?;
            let socket = state.bound_socket_path.read().clone();
            (!socket.as_os_str().is_empty()).then_some(socket)
        }
        #[cfg(not(unix))]
        None
    }

    pub(super) fn script(
        &self,
        bound: &NativeBinding,
    ) -> Result<super::super::neutral_script::ScriptAdapter, String> {
        Self::script_for(bound, self.instance_socket())
    }

    pub(super) fn script_for(
        bound: &NativeBinding,
        instance_socket: Option<std::path::PathBuf>,
    ) -> Result<super::super::neutral_script::ScriptAdapter, String> {
        let parent = bound
            .store
            .database_path()
            .parent()
            .ok_or("script database parent unavailable")?;
        Ok(super::super::neutral_script::ScriptAdapter {
            runs_db: bound.store.database_path().into(),
            input_directory: parent.join("neutral-script-inputs"),
            instance_socket,
        })
    }

    pub(super) fn reusable<'a>(registry: &mut HostRegistry<'a>, host: &'a Self) {
        super::super::neutral_script::register(registry, host)
            .expect("closed script handler is distinct");
        // These fixed handler identities are disjoint from configured native families.
        for (name, kind) in [
            (
                super::super::native_cohort::HANDLER,
                crate::workflows::neutral_admission::ReusableHandlerKind::Subflow,
            ),
            (
                "host.http",
                crate::workflows::neutral_admission::ReusableHandlerKind::Http,
            ),
            (
                "host.subflow",
                crate::workflows::neutral_admission::ReusableHandlerKind::Subflow,
            ),
        ] {
            registry
                .register_reusable_handler(
                    HandlerRef {
                        name: name.into(),
                        version: 1,
                    },
                    kind,
                    host,
                )
                .expect("closed reusable handlers are distinct");
        }
    }
}

pub(super) fn authoring_invocation(
    publication: &NeutralPublication,
    descriptor: &ActivityDescriptor,
    instance: &ActivityInstance,
) -> NeutralInvocation {
    NeutralInvocation {
        fence: super::super::neutral_execution::NeutralAttemptFence {
            run: "preview".into(),
            execution: "preview".into(),
            activation: 1,
            attempt: 1,
            scope: None,
        },
        publication: publication.clone().into(),
        descriptor: descriptor.clone(),
        instance: instance.clone(),
        inputs: BTreeMap::new(),
        subject: None,
    }
}

pub(super) fn script_target(descriptor: &ActivityDescriptor) -> bool {
    matches!(descriptor.target, Some(ReusableTarget::Script { .. }))
}

pub(super) fn subflow_target(descriptor: &ActivityDescriptor) -> bool {
    matches!(descriptor.target, Some(ReusableTarget::Subflow { .. }))
}

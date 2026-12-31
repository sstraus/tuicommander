use super::*;

impl NeutralHost for NativeHost {
    fn reconciliation_interval_ms(&self) -> Option<i64> {
        Some(super::super::native_worker::TICK_MS)
    }
    fn periodically_reconciles(&self, effect: &NeutralEffect) -> bool {
        super::super::native_worker::observes_worker(effect)
    }
    fn question_deadline_ms(&self, effect: &NeutralEffect) -> Option<i64> {
        (effect.invocation.descriptor.handler.name == "host.approval"
            && effect.invocation.instance.config.contains_key("timeout_ms"))
        .then(|| {
            effect
                .question
                .as_ref()
                .map(|question| question.deadline_ms)
        })
        .flatten()
    }
    fn rebind(&self, store: &RunStore, run: &str) -> Result<(), String> {
        if self.bound(run) {
            return Ok(());
        }
        let state = self
            .state
            .upgrade()
            .ok_or("native provider owner unavailable")?;
        if let Some(context) = NativeContext::restore_binding(&state, store, run)? {
            self.bind_run(store, run, context)?;
        }
        Ok(())
    }
    fn bound(&self, run: &str) -> bool {
        self.bindings.lock().get(run).is_some_and(|bound| {
            bound.context.actor().is_none_or(|agent| {
                self.state
                    .upgrade()
                    .is_some_and(|state| state.agent_capabilities.contains_key(agent))
            })
        })
    }
    fn preview(&self, invocation: &NeutralInvocation) -> Result<EffectPreparation, String> {
        let context = self.publication_context(&invocation.publication.project)?;
        let mut invocation = invocation.clone();
        invocation.instance.config = invocation
            .descriptor
            .config
            .resolve(&invocation.instance.config, "preview config")?;
        invocation.inputs = invocation
            .descriptor
            .inputs
            .resolve(&invocation.inputs, "preview inputs")?;
        if let Some(schema) = &invocation.descriptor.subject {
            schema.resolve(invocation.subject.as_ref())?;
        }
        self.publication(
            context.as_ref(),
            &invocation.publication,
            &invocation.descriptor,
            &invocation.instance,
        )?;
        if self.native(&invocation.descriptor) {
            native_dispatch::validate_request(
                &invocation.descriptor.handler.name,
                &invocation.inputs,
            )?;
        }
        self.prepare(&invocation)
    }
    fn context(&self, invocation: &NeutralInvocation) -> Result<Box<dyn HostContext>, String> {
        let bound = self.binding(invocation)?;
        Ok(Box::new(
            bound.context.with_run(&invocation.fence.run, bound.store),
        ))
    }
    fn context_for_execution(
        &self,
        root: &NeutralInvocation,
        invocation: &NeutralInvocation,
        snapshot: &super::super::neutral_execution::NeutralExecution,
    ) -> Result<Box<dyn HostContext>, String> {
        use super::super::native_cohort;

        let bound = self.binding(root)?;
        let mut context = bound.context.with_run(&root.fence.run, bound.store);
        if invocation.descriptor.handler.name == native_cohort::HANDLER
            && snapshot.run.id == root.fence.run
        {
            context = context.with_created_story_ids(native_cohort::created_story_ids(snapshot));
        }
        Ok(Box::new(context))
    }
    fn registry(&self) -> HostRegistry<'_> {
        let mut registry = HostRegistry::default();
        for descriptor in self.catalog.descriptors() {
            registry.handlers.insert(descriptor.handler.clone(), self);
        }
        Self::reusable(&mut registry, self);
        for installed in self.installed.read().values() {
            for descriptor in installed.catalog.descriptors() {
                registry.handlers.insert(descriptor.handler.clone(), self);
                for capability in &descriptor.required_capabilities {
                    registry.capabilities.insert(capability.clone(), self);
                }
            }
        }
        registry
    }
    fn prepare(&self, invocation: &NeutralInvocation) -> Result<EffectPreparation, String> {
        if !self.native(&invocation.descriptor) {
            if families::subflow_target(&invocation.descriptor) {
                return Ok(EffectPreparation {
                    mutation: false,
                    resources: BTreeSet::new(),
                    approval: None,
                    model_tools: None,
                    hold_resources_for_run: false,
                });
            }
            if families::script_target(&invocation.descriptor) {
                return super::super::neutral_script::ScriptAdapter::prepare(invocation);
            }
            if super::super::native_agent::is_model(&invocation.descriptor.handler.name) {
                self.family(invocation, true)?;
                let state = self
                    .state
                    .upgrade()
                    .ok_or("native provider owner unavailable")?;
                let runtime = crate::acp_commands::ego_config(&state).map_err(|e| e.message)?;
                return native_model::prepare(invocation, &runtime);
            }
            if invocation.descriptor.handler.name == "host.approval" {
                self.family(invocation, true)?;
                super::super::native_approval::validate(invocation)?;
                let mut question = self.question(invocation)?;
                question.title = super::super::native_approval::title(invocation)?;
                return Ok(EffectPreparation {
                    mutation: false,
                    resources: BTreeSet::new(),
                    approval: Some(question),
                    model_tools: None,
                    hold_resources_for_run: false,
                });
            }
            return self
                .connector(invocation, None, true)?
                .host()
                .prepare(invocation);
        }
        if invocation.descriptor.handler.name == "native.issue.triage" {
            // Triage is a tool-less mediated model parent (coordinator T1, 2026-11-12):
            // the policy lets its session bind; a model parent owns no resources.
            return Ok(EffectPreparation {
                mutation: false,
                resources: BTreeSet::new(),
                approval: None,
                model_tools: Some(super::super::neutral_model_tools::ModelToolPolicy {
                    tools: BTreeMap::new(),
                    max_calls: 1,
                    max_concurrency: 1,
                }),
                hold_resources_for_run: false,
            });
        }
        if matches!(
            invocation.descriptor.handler.name.as_str(),
            "native.review.bounded" | "native.correction.policy.assess"
        ) {
            super::super::native_review_policy::policy(&invocation.instance)?;
        }
        if matches!(
            invocation.descriptor.handler.name.as_str(),
            super::super::native_worker::HANDLER | super::super::native_worker::STOP_HANDLER
        ) {
            return super::super::native_worker::prepare(invocation);
        }
        if super::super::native_fanout::handles(&invocation.descriptor.handler.name) {
            super::super::native_fanout::validate(
                &invocation.descriptor.handler.name,
                &invocation.inputs,
            )?;
            let workspace = self
                .bindings
                .lock()
                .get(&invocation.fence.run)
                .and_then(|b| b.context.workspace.as_ref().map(|w| w.git_dir.clone()))
                .unwrap_or_else(|| invocation.publication.project.clone());
            return Ok(EffectPreparation {
                mutation: true,
                resources: BTreeSet::from([format!("native:workspace:{}", workspace)]),
                approval: None,
                model_tools: None,
                hold_resources_for_run: false,
            });
        }
        let mutation = matches!(
            invocation.descriptor.handler.name.as_str(),
            "native.issue.effect"
                | super::super::native_issue_prepare::HANDLER
                | super::super::native_issue_publication::HANDLER
                | "native.issue.handoff"
                | "native.commit.create"
                | "native.publication.push"
                | "native.publication.github"
                | "native.story.transition"
                | "native.story.create"
                | super::super::native_operator::HANDLER
        );
        let bound = self.bindings.lock().get(&invocation.fence.run).cloned();
        let workspace = bound
            .as_ref()
            .and_then(|b| b.context.workspace.as_ref().map(|w| w.git_dir.clone()))
            .unwrap_or_else(|| invocation.publication.project.clone());
        let mut resources = BTreeSet::from([format!("native:workspace:{}", workspace)]);
        let mut title =
            if invocation.descriptor.handler.name == super::super::native_operator::HANDLER {
                super::super::native_operator::request(&invocation.inputs)?.question
            } else {
                None
            };
        if matches!(
            invocation.descriptor.handler.name.as_str(),
            "native.publication.github" | super::super::native_issue_publication::HANDLER
        ) {
            let r: native_github::GitHubRequest = serde_json::from_value(
                if invocation.descriptor.handler.name
                    == super::super::native_issue_publication::HANDLER
                {
                    invocation.inputs["request"]["publication"].clone()
                } else {
                    invocation.inputs["request"].clone()
                },
            )
            .map_err(|e| e.to_string())?;
            native_github::validate(&r)?;
            if matches!(r.action, native_github::GitHubAction::MergePr { .. })
                && let Some(bound) = &bound
            {
                native_github::merge::require_opt_in(bound, invocation)?;
            }
            resources.insert(format!("native:github:{}:{}", r.account, r.repository));
        }
        if invocation.descriptor.handler.name == "native.issue.effect" {
            let request: super::super::native_issue_effect::IssueEffectRequest =
                serde_json::from_value(invocation.inputs["request"].clone())
                    .map_err(|e| e.to_string())?;
            request.validate()?;
            resources.insert(format!(
                "native:github:issue:{}:{}:{}",
                request.source.account, request.source.repository, request.source.number
            ));
            title = Some(request.approval_title());
        }
        let covered = (invocation.descriptor.handler.name == "native.story.transition"
            && bound.as_ref().is_some_and(|b| {
                serde_json::from_value::<super::super::native_story::StoryRequest>(
                    invocation.inputs["request"].clone(),
                )
                .is_ok_and(|r| {
                    super::super::native_story::transition_covered(
                        &b.context,
                        &b.store,
                        &invocation.fence.run,
                        &r,
                    )
                })
            }))
            || invocation.descriptor.handler.name == "native.commit.create"
                && bound.as_ref().is_some_and(|b| {
                    serde_json::from_value::<super::super::native_git::CommitRequest>(
                        invocation.inputs["request"].clone(),
                    )
                    .is_ok_and(|r| {
                        super::super::native_git::run_covered(
                            &b.context,
                            &b.store,
                            &invocation.fence.run,
                            &r,
                        )
                    })
                });
        Ok(EffectPreparation {
            mutation,
            resources,
            approval: if mutation
                && !covered
                && !bound
                    .as_ref()
                    .map(|b| Self::unasked(b, invocation))
                    .transpose()?
                    .unwrap_or(false)
            {
                let mut question = self.question(invocation)?;
                if let Some(title) = title {
                    question.title = title;
                }
                Some(question)
            } else {
                None
            },
            model_tools: None,
            hold_resources_for_run: false,
        })
    }
    fn invoke_effect(&self, effect: NeutralEffect) -> ObservationFuture {
        if super::super::native_fanout::handles(&effect.invocation.descriptor.handler.name) {
            let binding = self.binding(&effect.invocation);
            return Box::pin(async move {
                super::super::native_fanout::invoke(&binding?, &effect).await
            });
        }
        if effect.invocation.descriptor.handler.name == super::super::native_worker::STOP_HANDLER {
            return self.worker_stop(effect);
        }
        if super::super::native_worker::owns(&effect) {
            return self.worker(effect, super::super::native_worker::Action::Launch);
        }
        if matches!(
            effect.invocation.descriptor.handler.name.as_str(),
            "native.issue.triage" | "native.issue.handoff"
        ) {
            return self.issue_invoke(effect);
        }
        let binding = self.binding(&effect.invocation);
        if !self.native(&effect.invocation.descriptor) {
            let prepared = (|| {
                let bound = binding?;
                let state = bound
                    .context
                    .current(Some(crate::agent_capabilities::Capability::Operator))?;
                if !effect.dispatched
                    || !effect.approved()
                    || self.prepare(&effect.invocation)? != effect.preparation
                    || bound
                        .store
                        .neutral_execution(&effect.key.fence.run)?
                        .effect(&effect.key)?
                        != &effect
                {
                    return Err(
                        "configured effect lacks exact current ledger approval/dispatch".into(),
                    );
                }
                Ok((bound, state))
            })();
            if effect.invocation.descriptor.handler.name == "host.approval" {
                return Box::pin(async move {
                    prepared?;
                    Ok(super::super::neutral_http::completed(BTreeMap::from([(
                        "approved".into(),
                        serde_json::json!(true),
                    )])))
                });
            }
            if families::script_target(&effect.invocation.descriptor) {
                let instance_socket = self.instance_socket();
                return Box::pin(async move {
                    let (bound, state) = prepared?;
                    let adapter = Self::script_for(&bound, instance_socket)?;
                    let checkout = match super::super::delivery_checkout::workspace(
                        &state,
                        &bound.store,
                        &effect,
                    )
                    .await
                    {
                        Ok(checkout) => checkout,
                        // The script did not start, so the step failed without effect.
                        Err(diagnostic) => {
                            return Ok(super::super::neutral_script::not_started(diagnostic));
                        }
                    };
                    tokio::task::spawn_blocking(move || {
                        bound
                            .context
                            .current(Some(crate::agent_capabilities::Capability::Operator))?;
                        let workspace = checkout
                            .as_deref()
                            .unwrap_or(bound.context.workspace_path());
                        if let Some(refused) =
                            super::super::delivery_merge::refusal(&bound.store, &effect)?
                        {
                            return Ok(refused);
                        }
                        let observation = adapter.invoke(&effect, workspace).effect;
                        Ok(super::super::delivery_merge::conclude(
                            &bound.store,
                            &adapter,
                            &effect,
                            observation,
                        ))
                    })
                    .await
                    .map_err(|e| format!("script worker ownership uncertain: {e}"))?
                });
            }
            if super::super::native_agent::is_model(&effect.invocation.descriptor.handler.name) {
                return self.invoke_model(effect, prepared);
            }
            let adapter = prepared.and_then(|(bound, _)| {
                self.connector(&effect.invocation, Some(bound.context.clone()), true)
                    .map(|adapter| (bound.context, adapter))
            });
            return Box::pin(async move {
                let (context, adapter) = adapter?;
                context.current(Some(crate::agent_capabilities::Capability::Operator))?;
                adapter.host().invoke_effect(effect).await
            });
        }
        Box::pin(async move {
            let bound = binding?;
            tokio::task::spawn_blocking(move || native_dispatch::invoke(&bound, &effect))
                .await
                .map_err(|e| format!("native worker ownership uncertain: {e}"))
        })
    }

    fn reconcile(&self, effect: NeutralEffect) -> ObservationFuture {
        if super::super::native_fanout::handles(&effect.invocation.descriptor.handler.name) {
            let binding = self.binding(&effect.invocation);
            return Box::pin(
                async move { super::super::native_fanout::reconcile(&binding?, &effect) },
            );
        }
        if matches!(
            effect.invocation.descriptor.handler.name.as_str(),
            "native.review.change" | "native.review.bounded"
        ) && let Some(observation) = &effect.observation
            && observation.stopped
        {
            let observation = observation.clone();
            return Box::pin(async move { Ok(observation) });
        }
        if super::super::native_publication_recovery::owns(&effect) {
            let binding = self.binding(&effect.invocation);
            return Box::pin(async move {
                let bound = binding?;
                tokio::task::spawn_blocking(move || {
                    tokio::runtime::Handle::current().block_on(
                        super::super::native_publication_recovery::reconcile(&bound, &effect),
                    )
                })
                .await
                .map_err(|error| format!("publication recovery worker failed: {error}"))?
            });
        }
        if effect.invocation.descriptor.handler.name == super::super::native_worker::STOP_HANDLER {
            return self.worker_stop(effect);
        }
        if super::super::native_worker::owns(&effect) {
            return self.worker(effect, super::super::native_worker::Action::Observe);
        }
        if effect.invocation.descriptor.handler.name == super::super::native_operator::HANDLER {
            let binding = self.binding(&effect.invocation);
            return Box::pin(async move {
                let bound = binding?;
                let request = super::super::native_operator::request(&effect.invocation.inputs)?;
                let receipt = super::super::native_operator::receipt(&effect, &request)?;
                if receipt.answer.accept
                    && !matches!(
                        request.decision,
                        super::super::native_operator::OperatorKind::Resume
                    )
                {
                    return Err("original operator action requires retained service evidence; no write repeated".into());
                }
                Ok(native_dispatch::invoke(&bound, &effect))
            });
        }
        if super::super::native_agent::is_model(&effect.invocation.descriptor.handler.name) {
            return self.reconcile_model(effect);
        }
        if super::super::native_batch::HANDLERS
            .contains(&effect.invocation.descriptor.handler.name.as_str())
        {
            // The ledger write and its receipt commit together: an absent receipt means
            // nothing was recorded, and recovery never repeats the write.
            let binding = self.binding(&effect.invocation);
            return Box::pin(async move {
                let bound = binding?;
                super::super::native_batch::retained(
                    &bound.store,
                    &effect.key.fence.run,
                    &effect.key.digest,
                )?
                .ok_or("batch effect has no retained receipt; no ledger write repeated")?;
                Ok(native_dispatch::invoke(&bound, &effect))
            });
        }
        if effect.invocation.descriptor.handler.name == super::super::native_issue_prepare::HANDLER
        {
            let binding = self.binding(&effect.invocation);
            return Box::pin(async move {
                let bound = binding?;
                let backend = crate::stories::story_backend_for(
                    &bound.context.workspace_path().to_string_lossy(),
                )?;
                let receipt = super::super::native_issue_prepare::reconcile(
                    &bound,
                    &effect,
                    backend.as_ref(),
                )?;
                Ok(super::super::neutral_http::completed(BTreeMap::from([(
                    "receipt".into(),
                    serde_json::to_value(receipt).map_err(|e| e.to_string())?,
                )])))
            });
        }
        if effect.invocation.descriptor.handler.name == "native.story.create" {
            let binding = self.binding(&effect.invocation);
            return Box::pin(async move {
                let bound = binding?;
                let receipt = super::super::native_story_create::reconcile(
                    &bound.context,
                    &bound.store,
                    &effect,
                )?;
                Ok(super::super::neutral_http::completed(BTreeMap::from([(
                    "receipt".into(),
                    serde_json::to_value(receipt).map_err(|e| e.to_string())?,
                )])))
            });
        }
        if effect.invocation.descriptor.handler.name == "native.issue.handoff" {
            return self.issue_observe(effect, false);
        }
        if families::script_target(&effect.invocation.descriptor) {
            let bound = self.binding(&effect.invocation);
            // Nobody waits for the checkout any more, so its script never starts.
            if let Ok(bound) = &bound
                && super::super::delivery_checkout::creating(&bound.store, &effect)
            {
                return Box::pin(async {
                    Ok(super::super::neutral_script::not_started(
                        super::super::delivery_checkout::INTERRUPTED.into(),
                    ))
                });
            }
            let adapter = bound.and_then(|b| Ok((self.script(&b)?, b)));
            return Box::pin(async move {
                let (adapter, bound) = adapter?;
                let unknown = adapter.reconcile(&effect);
                Ok(
                    super::super::delivery_merge::recover(&bound.store, adapter, effect, unknown)
                        .await,
                )
            });
        }
        if !self.native(&effect.invocation.descriptor)
            && !super::super::native_agent::is_model(&effect.invocation.descriptor.handler.name)
        {
            let adapter = self
                .binding(&effect.invocation)
                .and_then(|b| self.connector(&effect.invocation, Some(b.context), true));
            return match adapter {
                Ok(adapter) => adapter.host().reconcile(effect),
                Err(error) => Box::pin(async { Err(error) }),
            };
        }
        Box::pin(async {
            Err("original native/model effect requires retained service evidence; no operation repeated".into())
        })
    }

    fn original_stopped(&self, effect: &NeutralEffect) -> Result<(), String> {
        if !families::script_target(&effect.invocation.descriptor) {
            return Ok(());
        }
        self.script(&self.binding(&effect.invocation)?)?
            .original_stopped(effect)
    }

    fn forget_original(&self, effect: &NeutralEffect) {
        if families::script_target(&effect.invocation.descriptor)
            && !effect.preparation.mutation
            && let Ok(bound) = self.binding(&effect.invocation)
            && let Ok(adapter) = self.script(&bound)
        {
            adapter.forget_original(effect);
        }
    }

    fn cancel(&self, effect: NeutralEffect) -> ObservationFuture {
        if super::super::native_worker::owns(&effect) {
            return self.worker(effect, super::super::native_worker::Action::Cancel);
        }
        if effect.invocation.descriptor.handler.name == "native.issue.handoff" {
            return self.issue_observe(effect, true);
        }
        if super::super::native_agent::is_model(&effect.invocation.descriptor.handler.name) {
            return self.cancel_model(effect);
        }
        if families::script_target(&effect.invocation.descriptor) {
            let bound = self.binding(&effect.invocation);
            // The runtime aborted the step before this call, so a script that
            // still waited for its checkout never starts.
            if let Ok(bound) = &bound
                && super::super::delivery_checkout::creating(&bound.store, &effect)
            {
                return Box::pin(async {
                    Ok(super::super::neutral_script::not_started(
                        "cancelled before the delivery checkout was ready".into(),
                    ))
                });
            }
            let adapter = bound.and_then(|b| Ok((self.script(&b)?, b)));
            return Box::pin(async move {
                let (adapter, bound) = adapter?;
                let unknown = adapter.cancel(&effect);
                Ok(
                    super::super::delivery_merge::recover(&bound.store, adapter, effect, unknown)
                        .await,
                )
            });
        }
        if !self.native(&effect.invocation.descriptor)
            && !super::super::native_agent::is_model(&effect.invocation.descriptor.handler.name)
        {
            let adapter = self
                .binding(&effect.invocation)
                .and_then(|b| self.connector(&effect.invocation, Some(b.context), true));
            return match adapter {
                Ok(adapter) => adapter.host().cancel(effect),
                Err(error) => Box::pin(async { Err(error) }),
            };
        }
        self.reconcile(effect)
    }
}

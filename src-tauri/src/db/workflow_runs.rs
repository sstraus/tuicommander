//! The schema of `workflow_runs.sqlite3`: neutral run ledgers and the native
//! ledgers beside them, one migration list.
//!
//! Append a migration to change the layout; never edit a shipped one.

use super::Schema;

/// Neutral runs, their event ledger, summaries, bindings and resource claims.
const NEUTRAL_RUNS: &str = "CREATE TABLE IF NOT EXISTS neutral_workflow_runs (
            id TEXT PRIMARY KEY, project TEXT NOT NULL, request_id TEXT NOT NULL,
            request_hash TEXT NOT NULL, contract_version INTEGER NOT NULL,
            UNIQUE(project,request_id)
        );
        CREATE TABLE IF NOT EXISTS neutral_workflow_events (
            run_id TEXT NOT NULL REFERENCES neutral_workflow_runs(id),
            sequence INTEGER NOT NULL CHECK(sequence > 0), command_id TEXT NOT NULL,
            event_json TEXT NOT NULL, sha256 TEXT NOT NULL,
            PRIMARY KEY(run_id,sequence), UNIQUE(run_id,command_id)
        );
        CREATE TABLE IF NOT EXISTS neutral_run_summaries (
            run_id TEXT PRIMARY KEY REFERENCES neutral_workflow_runs(id), project TEXT NOT NULL,
            active INTEGER NOT NULL, sequence INTEGER NOT NULL, value_json TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS neutral_run_summaries_project ON neutral_run_summaries(project, active);
        CREATE TABLE IF NOT EXISTS neutral_native_bindings (
            run_id TEXT PRIMARY KEY REFERENCES neutral_workflow_runs(id) ON DELETE CASCADE,
            provenance TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS neutral_effect_resources (
            resource TEXT PRIMARY KEY, run_id TEXT NOT NULL REFERENCES neutral_workflow_runs(id),
            effect_id TEXT NOT NULL
        );";

/// Trigger intents, resource ownership, self-event receipts, baselines and the
/// GitHub source state of polled triggers.
pub(super) const TRIGGERS: &str = "CREATE TABLE IF NOT EXISTS neutral_trigger_mapping_waits(project TEXT NOT NULL,binding_id TEXT NOT NULL,resource TEXT NOT NULL,generation TEXT NOT NULL,event TEXT NOT NULL,PRIMARY KEY(project,binding_id,resource,generation));
 CREATE TABLE IF NOT EXISTS neutral_trigger_intents (
 receipt TEXT PRIMARY KEY, project TEXT NOT NULL, binding_id TEXT NOT NULL,
 resource TEXT NOT NULL, generation TEXT NOT NULL, replay_id TEXT NOT NULL,
 document TEXT NOT NULL, run_id TEXT,
 UNIQUE(project,binding_id,resource,generation,replay_id));
 CREATE TABLE IF NOT EXISTS neutral_trigger_resources (
 project TEXT NOT NULL,binding_id TEXT NOT NULL,resource TEXT NOT NULL,
 active_run TEXT,pending_receipt TEXT,
 PRIMARY KEY(project,binding_id,resource));
 CREATE TABLE IF NOT EXISTS neutral_trigger_self_events (
 project TEXT NOT NULL,binding_id TEXT NOT NULL,resource TEXT NOT NULL,generation TEXT NOT NULL,
 effect_digest TEXT NOT NULL, PRIMARY KEY(project,binding_id,resource,generation));
 CREATE TABLE IF NOT EXISTS neutral_trigger_self_writes (
 project TEXT NOT NULL,binding_id TEXT NOT NULL,resource TEXT NOT NULL,base_generation TEXT NOT NULL,
 label TEXT NOT NULL,effect_digest TEXT NOT NULL,
 PRIMARY KEY(project,binding_id,resource,base_generation,label));
 CREATE TABLE IF NOT EXISTS neutral_trigger_baselines (
 project TEXT NOT NULL,binding_id TEXT NOT NULL,revision INTEGER NOT NULL,
 PRIMARY KEY(project,binding_id));
 CREATE TABLE IF NOT EXISTS neutral_github_sources(resource TEXT PRIMARY KEY,document TEXT NOT NULL);";

/// Review admission tickets and assessment check receipts.
pub(super) const REVIEW_POLICY: &str = "CREATE TABLE IF NOT EXISTS native_review_policies (
        run TEXT NOT NULL, scope TEXT NOT NULL, policy TEXT NOT NULL, PRIMARY KEY(run,scope));
        CREATE TABLE IF NOT EXISTS native_review_admissions (
        run TEXT NOT NULL, scope TEXT NOT NULL, effect TEXT NOT NULL, ordinal INTEGER NOT NULL,
        PRIMARY KEY(run,scope,effect), UNIQUE(run,scope,ordinal));
        CREATE TABLE IF NOT EXISTS native_policy_checks (
        run TEXT NOT NULL, scope TEXT NOT NULL, effect TEXT NOT NULL, check_id TEXT NOT NULL,
        receipt TEXT, PRIMARY KEY(run,effect,check_id));";

/// Story batch receipts, cohorts, members, pins and verdicts.
pub(super) const BATCH: &str = "CREATE TABLE IF NOT EXISTS native_batch_receipts (
         run TEXT NOT NULL, effect TEXT NOT NULL, receipt TEXT NOT NULL, PRIMARY KEY(run,effect));
         CREATE TABLE IF NOT EXISTS native_batch_cohorts (
         run TEXT NOT NULL, plan TEXT NOT NULL, cohort TEXT NOT NULL, PRIMARY KEY(run,plan));
         CREATE TABLE IF NOT EXISTS native_batch_members (
         run TEXT NOT NULL, plan TEXT NOT NULL, story TEXT NOT NULL, generation INTEGER NOT NULL,
         admit TEXT, known TEXT, landing TEXT, landed_commit TEXT, batch INTEGER,
         PRIMARY KEY(run,plan,story,generation), UNIQUE(run,landing));
         CREATE TABLE IF NOT EXISTS native_batch_pins (
         run TEXT NOT NULL, plan TEXT NOT NULL, generation INTEGER NOT NULL, members TEXT NOT NULL,
         commit_id TEXT NOT NULL, tree TEXT NOT NULL, PRIMARY KEY(run,plan,generation));
         CREATE TABLE IF NOT EXISTS native_batch_verdicts (
         run TEXT NOT NULL, plan TEXT NOT NULL, generation INTEGER NOT NULL, fix_story TEXT,
         report TEXT NOT NULL, PRIMARY KEY(run,plan,generation));";

/// Story proposal caps and reservations of native story creation.
pub(super) const STORY_PROPOSALS: &str = "CREATE TABLE IF NOT EXISTS native_story_proposal_caps (
        run TEXT NOT NULL, review TEXT NOT NULL, cap INTEGER NOT NULL,
        PRIMARY KEY(run, review));
        CREATE TABLE IF NOT EXISTS native_story_proposal_reservations (
        run TEXT NOT NULL, review TEXT NOT NULL, proposal TEXT NOT NULL,
        responsible TEXT NOT NULL, payload TEXT NOT NULL, effect TEXT NOT NULL,
        PRIMARY KEY(run, review, proposal));";

pub(crate) const WORKFLOW_RUNS_SCHEMA: Schema = Schema {
    name: "workflow runs",
    migrations: &[
        &[NEUTRAL_RUNS],
        &["ALTER TABLE neutral_workflow_runs ADD COLUMN initiating_session TEXT"],
        &["CREATE TABLE neutral_run_mail_intents (
            run_id TEXT NOT NULL,
            event_sequence INTEGER NOT NULL,
            kind TEXT NOT NULL CHECK(kind IN ('clarification', 'terminal')),
            PRIMARY KEY(run_id, event_sequence),
            FOREIGN KEY(run_id, event_sequence)
                REFERENCES neutral_workflow_events(run_id, sequence) ON DELETE CASCADE
        )"],
        &[
            "ALTER TABLE neutral_run_mail_intents ADD COLUMN settled INTEGER NOT NULL DEFAULT 0",
            "CREATE INDEX neutral_run_mail_pending ON neutral_run_mail_intents(settled)",
        ],
        &["CREATE TABLE neutral_run_escalations (
            run_id TEXT NOT NULL,
            event_sequence INTEGER NOT NULL,
            reason TEXT NOT NULL,
            telegram_state TEXT NOT NULL DEFAULT 'pending',
            PRIMARY KEY(run_id, event_sequence),
            FOREIGN KEY(run_id, event_sequence)
                REFERENCES neutral_workflow_events(run_id, sequence) ON DELETE CASCADE
        )"],
        // These tables were created on first use before this migration, so an
        // upgraded file may already hold them with this exact layout.
        &[TRIGGERS, REVIEW_POLICY, BATCH, STORY_PROPOSALS],
        // The cache omits effects. Recover their release state from retained decisions;
        // missing/stale summaries and malformed ledger JSON keep the legacy wake.
        &[
            "ALTER TABLE neutral_run_summaries ADD COLUMN quiescent INTEGER NOT NULL DEFAULT 0",
            "WITH effect_events AS MATERIALIZED (
    SELECT run_id, sequence,
           json_extract(event_json, '$.kind.decision.decision') AS decision
    FROM neutral_workflow_events
    WHERE CASE WHEN json_valid(event_json)
          THEN json_extract(event_json, '$.kind.decision.type') = 'effect'
          ELSE 0 END
), effect_states AS MATERIALIZED (
    SELECT run_id, json_extract(decision, '$.key.digest') AS digest,
           max(json_extract(decision, '$.type') = 'dispatch') AS dispatched,
           max(json_extract(decision, '$.type') = 'resolve_mutation') AS resolved,
           max(CASE WHEN json_extract(decision, '$.type') IN ('observe', 'refuse')
                    THEN sequence END) AS observation_sequence
    FROM effect_events
    WHERE json_extract(decision, '$.key.digest') IS NOT NULL
    GROUP BY run_id, json_extract(decision, '$.key.digest')
)
UPDATE neutral_run_summaries AS summary SET quiescent = 1
WHERE active = 0
  AND CASE WHEN json_valid(value_json)
      THEN json_extract(value_json, '$.status.type') IN
           ('completed', 'cancelled', 'expired', 'limited', 'failed')
      ELSE 0 END
  AND sequence = (SELECT max(sequence) FROM neutral_workflow_events
                  WHERE run_id = summary.run_id)
  AND NOT EXISTS (
      SELECT 1 FROM neutral_workflow_events
      WHERE run_id = summary.run_id AND NOT json_valid(event_json)
  )
  AND NOT EXISTS (
      SELECT 1 FROM effect_events
      WHERE run_id = summary.run_id
        AND json_extract(decision, '$.type') IN ('dispatch', 'observe', 'resolve_mutation')
        AND json_extract(decision, '$.key.digest') IS NULL
  )
  AND NOT EXISTS (
      SELECT 1 FROM effect_states AS effect
      WHERE effect.run_id = summary.run_id AND effect.dispatched = 1
        AND effect.resolved = 0
        AND NOT EXISTS (
            SELECT 1 FROM effect_events AS observation
            WHERE observation.run_id = effect.run_id
              AND observation.sequence = effect.observation_sequence
              AND (json_extract(observation.decision, '$.type') = 'refuse'
                   OR (json_extract(observation.decision, '$.observation.outcome.type') = 'completed'
                       AND json_extract(observation.decision, '$.observation.stopped') = 1))
        )
  );",
        ],
        // Own PR head pushes, suppressed when the poller observes that head.
        &["CREATE TABLE neutral_trigger_self_heads (
            project TEXT NOT NULL, binding_id TEXT NOT NULL, resource TEXT NOT NULL,
            base_generation TEXT NOT NULL, head TEXT NOT NULL, effect_digest TEXT NOT NULL,
            PRIMARY KEY(project,binding_id,resource,base_generation,head)
        )"],
        &["CREATE TABLE native_worker_allocations (
            run TEXT NOT NULL REFERENCES neutral_workflow_runs(id) ON DELETE CASCADE,
            owner TEXT NOT NULL, branch TEXT NOT NULL, receipt TEXT,
            PRIMARY KEY(run, owner));
          CREATE TABLE native_worker_merges (
            run TEXT NOT NULL REFERENCES neutral_workflow_runs(id) ON DELETE CASCADE,
            effect TEXT NOT NULL, attempt TEXT NOT NULL, receipt TEXT,
            PRIMARY KEY(run, effect), UNIQUE(run, attempt));"],
    ],
};

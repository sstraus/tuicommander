use super::model::{Diagnostic, Validation};
use crate::workflows::{
    catalog::{CatalogClosure, HandlerRef, WorkflowCatalog},
    data_binding::{DataState, Datum, resolve_activity_inputs, resolve_bound, workflow_input_data},
    neutral_host::NeutralCatalogHost,
    neutral_publication::NeutralDefinition,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

fn diagnostic(path: String, message: String) -> Diagnostic {
    Diagnostic {
        path,
        code: "invalid_contract".into(),
        message,
    }
}
fn pointer(value: &str) -> String {
    value.replace('~', "~0").replace('/', "~1")
}

pub(crate) fn validate(
    definition: &NeutralDefinition,
    catalog: &WorkflowCatalog,
    handlers: &BTreeSet<HandlerRef>,
) -> Validation {
    let catalog = &catalog.for_draft(definition);
    let mut diagnostics = Vec::new();
    for (path, result) in [
        ("/definition", definition.validate_schema()),
        (
            "/definition/instances",
            CatalogClosure::from_instances(catalog, &definition.instances, handlers).map(|_| ()),
        ),
        (
            "/definition/subject",
            definition.validate_subject_bindings(catalog),
        ),
        ("/definition", definition.validate_input_bindings(catalog)),
    ] {
        if let Err(error) = result {
            diagnostics.push(diagnostic(path.into(), error));
        }
    }
    // Reuse the mapping validator per field to give the editor a precise link.
    let descriptors = definition
        .instances
        .iter()
        .map(|i| catalog.get(&i.descriptor))
        .collect::<Option<Vec<_>>>();
    if let (Some(descriptors), Ok(scopes)) = (
        descriptors,
        crate::workflows::scope_data::schemas(definition),
    ) {
        let outputs = descriptors.iter().map(|d| &d.outputs).collect::<Vec<_>>();
        for (activity, bindings) in &definition.input_bindings {
            for (field, source) in bindings {
                let target = descriptors.get(*activity).map(|d| &d.inputs);
                let fields = target
                    .and_then(|schema| schema.fields.get(field))
                    .map(|schema| BTreeMap::from([(field.clone(), schema.clone())]))
                    .unwrap_or_default();
                let target = crate::workflows::catalog::ObjectSchema { fields };
                if let Err(error) = crate::workflows::data_binding::validate_bindings(
                    &BTreeMap::from([(field.clone(), source.clone())]),
                    &definition.inputs,
                    &outputs,
                    &target,
                    *activity,
                    &scopes,
                ) {
                    diagnostics.push(diagnostic(
                        format!("/definition/input_bindings/{activity}/{}", pointer(field)),
                        error,
                    ));
                }
            }
        }
    }
    for (from, edges) in &definition.control.edges {
        for (port, to) in edges {
            if !definition.control.nodes.contains_key(from)
                || !definition.control.nodes.contains_key(to)
            {
                diagnostics.push(diagnostic(
                    format!(
                        "/definition/control/edges/{}/{}",
                        pointer(from),
                        pointer(port)
                    ),
                    "control edge names an unknown node".into(),
                ));
            }
        }
    }
    Validation {
        valid: diagnostics.is_empty(),
        diagnostics,
    }
}

pub(crate) fn preview(
    host: &dyn NeutralCatalogHost,
    project: &str,
    definition: NeutralDefinition,
    inputs: BTreeMap<String, Value>,
    subject: Option<BTreeMap<String, Value>>,
    catalog: &WorkflowCatalog,
    handlers: &BTreeSet<HandlerRef>,
) -> Result<Value, String> {
    let validation = validate(&definition, catalog, handlers);
    if !validation.valid {
        return Ok(json!({"validation":validation,"activities":[],"outputs":definition.outputs}));
    }
    let catalog = &catalog.for_draft(&definition);
    let (inputs, subject) = definition.validate_values(&inputs, subject.as_ref())?;
    let workflow = workflow_input_data(&inputs);
    let publication = crate::workflows::neutral_publication::preview_publication(
        project,
        definition.clone(),
        catalog,
        handlers,
    )?;
    let mut activities = Vec::new();
    for (index, instance) in definition.instances.iter().enumerate() {
        let descriptor = catalog
            .get(&instance.descriptor)
            .ok_or("preview descriptor unavailable")?;
        let bindings = definition.input_bindings.get(&index);
        let empty = BTreeMap::new();
        let scoped: BTreeMap<_, _> =
            descriptor
                .inputs
                .fields
                .keys()
                .filter(|name| {
                    definition.collections.values().any(|c| {
                        c.body == index && (&c.item_input == *name || &c.index_input == *name)
                    }) || definition
                        .loops
                        .values()
                        .any(|c| c.body == index && c.carried.fields.contains_key(*name))
                })
                .map(|name| {
                    (
                        name.clone(),
                        Datum {
                            state: DataState::Unknown,
                            provenance: BTreeSet::new(),
                        },
                    )
                })
                .collect();
        let in_scope = !scoped.is_empty()
            || definition.forks.values().any(|fork| {
                fork.branches
                    .values()
                    .any(|branch| branch.activity == index)
            });
        let resolution = resolve_activity_inputs(
            &descriptor.inputs,
            bindings,
            &inputs,
            &scoped,
            in_scope,
            &empty,
            &BTreeMap::new(),
        )
        .and_then(|resolved| {
            resolved.ok_or_else(|| {
                "upstream sample output is unknown; no effect intent prepared".into()
            })
        });
        let fields: BTreeMap<_, _> = descriptor
            .inputs
            .fields
            .iter()
            .map(|(name, schema)| {
                let datum = match &resolution {
                    Ok(resolved) => Datum {
                        state: resolved
                            .values
                            .get(name)
                            .cloned()
                            .map_or(DataState::Absent, DataState::Present),
                        provenance: resolved.provenance.get(name).cloned().unwrap_or_default(),
                    },
                    // An unavailable intent still shows the samples we do have; the full
                    // activity resolution above, not these samples, controls preparation.
                    Err(_) => scoped
                        .get(name)
                        .cloned()
                        .or_else(|| {
                            bindings.and_then(|b| b.get(name)).map(|source| {
                                resolve_bound(source, schema, &workflow, &empty, &BTreeMap::new())
                            })
                        })
                        .unwrap_or_else(|| Datum {
                            state: (if bindings.is_none() && !in_scope {
                                inputs.get(name).or(schema.default.as_ref())
                            } else {
                                schema.default.as_ref()
                            })
                            .cloned()
                            .map_or(DataState::Absent, DataState::Present),
                            provenance: BTreeSet::new(),
                        }),
                };
                (name.clone(), datum)
            })
            .collect();
        let preparation = resolution.and_then(|resolved| {
            super::super::run::neutral_api::preview_effect(
                host,
                &publication,
                descriptor,
                instance,
                &resolved.values,
                subject.as_ref(),
            )
        });
        let (effect_intent, unavailable_reason) = match preparation {
            Ok(value) => (Some(value), None),
            Err(error) => (None, Some(error)),
        };
        activities.push(json!({"activity":index,"inputs":fields,"outputs":descriptor.outputs,"outcomes":descriptor.outcomes,"effect_intent":effect_intent,"unavailable_reason":unavailable_reason}));
    }
    Ok(json!({"validation":validation,"activities":activities,"outputs":definition.outputs}))
}

//! The CDP half of the agent tool: accessibility tree, element geometry,
//! calls on DOM nodes, screenshots and evaluation. No policy lives here.
use super::mcp_guard::McpError;
use super::mcp_snapshot::AxNode;
use chromiumoxide::Page;
use chromiumoxide::cdp::browser_protocol::accessibility::{
    AxPropertyName, AxValue, GetFullAxTreeParams,
};
use chromiumoxide::cdp::browser_protocol::dom::{
    BackendNodeId, DescribeNodeParams, FocusParams, GetBoxModelParams, GetDocumentParams,
    QuerySelectorParams, ResolveNodeParams, ScrollIntoViewIfNeededParams,
};
use chromiumoxide::cdp::browser_protocol::page::{
    CaptureScreenshotFormat, CaptureScreenshotParams,
};
use chromiumoxide::cdp::js_protocol::runtime::{
    CallArgument, CallFunctionOnParams, EvaluateParams, RemoteObjectId,
};
use serde_json::Value;

pub(crate) type Result<T> = std::result::Result<T, McpError>;

pub(crate) fn fail(error: impl std::fmt::Display) -> McpError {
    McpError::new("browser_error", error.to_string())
}

fn text(value: &Option<AxValue>) -> String {
    match value.as_ref().and_then(|v| v.value.as_ref()) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

pub(crate) async fn fetch_ax(page: &Page) -> Result<Vec<AxNode>> {
    let tree = page
        .execute(GetFullAxTreeParams::default())
        .await
        .map_err(fail)?;
    Ok(tree
        .result
        .nodes
        .iter()
        .map(|n| {
            let mut node = AxNode {
                id: n.node_id.inner().clone(),
                parent: n.parent_id.as_ref().map(|p| p.inner().clone()),
                role: text(&n.role),
                name: text(&n.name),
                value: text(&n.value),
                backend_id: n.backend_dom_node_id.as_ref().map(|b| *b.inner()),
                ignored: n.ignored,
                children: n
                    .child_ids
                    .iter()
                    .flatten()
                    .map(|c| c.inner().clone())
                    .collect(),
                ..AxNode::default()
            };
            for property in n.properties.iter().flatten() {
                match property.name {
                    AxPropertyName::Disabled => {
                        node.disabled = property.value.value == Some(Value::Bool(true))
                    }
                    AxPropertyName::Checked => {
                        node.checked = property
                            .value
                            .value
                            .as_ref()
                            .map(|v| v.to_string().trim_matches('"').to_string())
                    }
                    AxPropertyName::Url => {
                        node.url = property
                            .value
                            .value
                            .as_ref()
                            .and_then(|v| v.as_str())
                            .map(str::to_owned)
                    }
                    _ => {}
                }
            }
            node
        })
        .collect())
}

/// The DOM node a CSS selector names (first match).
pub(crate) async fn query_selector(page: &Page, selector: &str) -> Result<Option<i64>> {
    let document = page
        .execute(GetDocumentParams::default())
        .await
        .map_err(fail)?;
    let found = page
        .execute(QuerySelectorParams::new(
            document.result.root.node_id,
            selector,
        ))
        .await
        .map_err(fail)?;
    if *found.result.node_id.inner() == 0 {
        return Ok(None);
    }
    let described = page
        .execute(
            DescribeNodeParams::builder()
                .node_id(found.result.node_id)
                .build(),
        )
        .await
        .map_err(fail)?;
    Ok(Some(*described.result.node.backend_node_id.inner()))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub(crate) fn center(&self) -> (f64, f64) {
        (self.x + self.width / 2.0, self.y + self.height / 2.0)
    }
}

/// The element's content box in CSS pixels, `None` while it has no layout.
pub(crate) async fn bounds(page: &Page, backend: i64) -> Result<Option<Rect>> {
    let model = match page
        .execute(
            GetBoxModelParams::builder()
                .backend_node_id(BackendNodeId::new(backend))
                .build(),
        )
        .await
    {
        Ok(model) => model.result.model,
        Err(_) => return Ok(None),
    };
    let q = &model.content.inner();
    if q.len() < 8 {
        return Ok(None);
    }
    let xs = [q[0], q[2], q[4], q[6]];
    let ys = [q[1], q[3], q[5], q[7]];
    let (x0, x1) = (
        xs.iter().copied().fold(f64::MAX, f64::min),
        xs.iter().copied().fold(f64::MIN, f64::max),
    );
    let (y0, y1) = (
        ys.iter().copied().fold(f64::MAX, f64::min),
        ys.iter().copied().fold(f64::MIN, f64::max),
    );
    Ok(Some(Rect {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    }))
}

/// The remote object of a DOM node; an error means the node left the document.
pub(crate) async fn object_of(page: &Page, backend: i64) -> Result<RemoteObjectId> {
    let resolved = page
        .execute(
            ResolveNodeParams::builder()
                .backend_node_id(BackendNodeId::new(backend))
                .build(),
        )
        .await
        .map_err(|_| {
            McpError::new(
                "browser_stale_ref",
                "the element is no longer on the page; take a new snapshot",
            )
        })?;
    resolved.result.object.object_id.ok_or_else(|| {
        McpError::new(
            "browser_stale_ref",
            "the element is no longer on the page; take a new snapshot",
        )
    })
}

pub(crate) async fn scroll_into_view(page: &Page, backend: i64) -> Result<()> {
    page.execute(
        ScrollIntoViewIfNeededParams::builder()
            .backend_node_id(BackendNodeId::new(backend))
            .build(),
    )
    .await
    .map(drop)
    .map_err(fail)
}

pub(crate) async fn focus(page: &Page, backend: i64) -> Result<()> {
    page.execute(
        FocusParams::builder()
            .backend_node_id(BackendNodeId::new(backend))
            .build(),
    )
    .await
    .map(drop)
    .map_err(fail)
}

/// Runs `function` with `this` bound to the node and returns its JSON value.
pub(crate) async fn call_on(
    page: &Page,
    backend: i64,
    function: &str,
    args: Vec<Value>,
) -> Result<Value> {
    let object = object_of(page, backend).await?;
    let mut params = CallFunctionOnParams::new(function);
    params.object_id = Some(object);
    params.arguments = Some(
        args.into_iter()
            .map(|value| CallArgument {
                value: Some(value),
                ..Default::default()
            })
            .collect(),
    );
    params.return_by_value = Some(true);
    params.await_promise = Some(true);
    let result = page.execute(params).await.map_err(fail)?;
    if let Some(exception) = result.result.exception_details {
        return Err(fail(exception.text));
    }
    Ok(result.result.result.value.unwrap_or(Value::Null))
}

/// Evaluates an expression in the page and returns its JSON value.
pub(crate) async fn evaluate(page: &Page, expression: &str) -> Result<Value> {
    let mut params = EvaluateParams::new(expression);
    params.return_by_value = Some(true);
    params.await_promise = Some(true);
    let result = page.execute(params).await.map_err(fail)?;
    if let Some(exception) = result.result.exception_details {
        return Err(fail(exception.text));
    }
    Ok(result.result.result.value.unwrap_or(Value::Null))
}

pub(crate) struct Shot {
    pub data_url: String,
}

/// A screenshot in CSS pixels; `quality` applies to WebP.
pub(crate) async fn screenshot(
    page: &Page,
    webp: bool,
    quality: i64,
    full_page: bool,
) -> Result<Shot> {
    let params = CaptureScreenshotParams {
        format: Some(if webp {
            CaptureScreenshotFormat::Webp
        } else {
            CaptureScreenshotFormat::Png
        }),
        quality: webp.then_some(quality),
        capture_beyond_viewport: full_page.then_some(true),
        ..Default::default()
    };
    let shot = page.execute(params).await.map_err(fail)?;
    let mime = if webp { "image/webp" } else { "image/png" };
    let encoded: &str = shot.result.data.as_ref();
    Ok(Shot {
        data_url: format!("data:{mime};base64,{encoded}"),
    })
}

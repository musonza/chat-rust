//! Keeps `openapi.yaml` in step with the routes in `src/http.rs`: a route
//! added, removed or renamed in one must change in the other.

use std::collections::BTreeSet;

const METHODS: [&str; 5] = ["get", "post", "put", "patch", "delete"];

/// `METHOD /path` for each `route.<method>("/path", ...)` call in `src/http.rs`
/// and its route modules.
fn registered_routes() -> BTreeSet<String> {
    let source = concat!(
        include_str!("../src/http.rs"),
        include_str!("../src/http/pins_and_mutes.rs"),
        include_str!("../src/http/presence.rs"),
    );
    let mut routes = BTreeSet::new();

    for method in METHODS {
        let call = format!("route.{method}(");
        let mut rest = source;

        while let Some(at) = rest.find(&call) {
            rest = &rest[at + call.len()..];
            let quoted = rest.trim_start();
            if let Some(path) = quoted
                .strip_prefix('"')
                .and_then(|after| after.split('"').next())
            {
                routes.insert(format!("{} {path}", method.to_uppercase()));
            }
        }
    }

    routes
}

/// `METHOD /path` for each operation under `paths:` in `openapi.yaml`. The
/// file keeps paths at two spaces of indent and methods at four.
fn documented_routes() -> BTreeSet<String> {
    let spec = include_str!("../openapi.yaml");
    let mut routes = BTreeSet::new();
    let mut in_paths = false;
    let mut path = None;

    for line in spec.lines() {
        if !line.starts_with(' ') && !line.is_empty() {
            in_paths = line == "paths:";
            continue;
        }
        if !in_paths {
            continue;
        }
        if let Some(key) = line.strip_prefix("  /") {
            path = key.strip_suffix(':').map(|key| format!("/{key}"));
        } else if let (Some(key), Some(path)) = (line.strip_prefix("    "), &path)
            && let Some(method) = key.strip_suffix(':')
            && METHODS.contains(&method)
        {
            routes.insert(format!("{} {path}", method.to_uppercase()));
        }
    }

    routes
}

#[test]
fn the_spec_documents_every_route() {
    let registered = registered_routes();
    let documented = documented_routes();

    assert!(
        registered.len() >= 20,
        "found too few routes: {registered:?}"
    );

    let undocumented: Vec<_> = registered.difference(&documented).collect();
    let stale: Vec<_> = documented.difference(&registered).collect();

    assert!(
        undocumented.is_empty() && stale.is_empty(),
        "openapi.yaml is out of date.\nMissing from the spec: {undocumented:#?}\nNo longer routed: {stale:#?}"
    );
}

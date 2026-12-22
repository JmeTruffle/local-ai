//! Splits the processes of the application from those of the managed model
//! server, so that `llama-server` (a child in our Job Object) is counted only
//! once, in its own row.

use std::collections::{HashMap, HashSet};

/// `parents` maps a PID to its parent PID. Returns the application tree
/// (rooted at `app`, without the server subtree) and the server tree
/// (rooted at `server`, if it is a descendant of `app`).
pub fn split(
    parents: &HashMap<u32, u32>,
    app: u32,
    server: Option<u32>,
) -> (HashSet<u32>, HashSet<u32>) {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for (&pid, &parent) in parents {
        if pid != parent {
            children.entry(parent).or_default().push(pid);
        }
    }
    let collect = |root: u32, skip: Option<u32>| {
        let mut seen = HashSet::new();
        let mut stack = vec![root];
        while let Some(pid) = stack.pop() {
            if Some(pid) == skip || !seen.insert(pid) {
                continue;
            }
            if let Some(next) = children.get(&pid) {
                stack.extend(next.iter().copied());
            }
        }
        seen
    };
    let app_tree = collect(app, server);
    let server_tree = match server {
        // Only a process below our own tree counts as ours.
        Some(pid) if pid != app && is_descendant(parents, pid, app) => collect(pid, None),
        _ => HashSet::new(),
    };
    (app_tree, server_tree)
}

fn is_descendant(parents: &HashMap<u32, u32>, pid: u32, ancestor: u32) -> bool {
    let mut current = pid;
    for _ in 0..64 {
        match parents.get(&current) {
            Some(&parent) if parent == ancestor => return true,
            Some(&parent) if parent != current => current = parent,
            _ => return false,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parents(pairs: &[(u32, u32)]) -> HashMap<u32, u32> {
        pairs.iter().copied().collect()
    }

    #[test]
    fn server_subtree_is_excluded_from_the_app_tree() {
        // 10 = app, 11/12 = WebView2, 20 = llama-server, 21 = its child, 30 = unrelated.
        let p = parents(&[(10, 1), (11, 10), (12, 11), (20, 10), (21, 20), (30, 1)]);
        let (app, server) = split(&p, 10, Some(20));
        assert_eq!(app, HashSet::from([10, 11, 12]));
        assert_eq!(server, HashSet::from([20, 21]));
    }

    #[test]
    fn a_server_outside_our_tree_is_not_ours() {
        let p = parents(&[(10, 1), (11, 10), (20, 1)]);
        let (app, server) = split(&p, 10, Some(20));
        assert_eq!(app, HashSet::from([10, 11]));
        assert!(server.is_empty());
    }

    #[test]
    fn without_a_server_the_whole_tree_is_the_app() {
        let p = parents(&[(10, 1), (11, 10), (20, 10)]);
        let (app, server) = split(&p, 10, None);
        assert_eq!(app, HashSet::from([10, 11, 20]));
        assert!(server.is_empty());
    }

    #[test]
    fn parent_cycles_terminate() {
        let p = parents(&[(10, 11), (11, 10), (20, 20)]);
        let (app, server) = split(&p, 10, Some(20));
        assert!(app.contains(&10));
        assert!(server.is_empty());
    }
}

//! Dependency graph topological sort with cycle breaking (`lib/libalpm/graph.c` & `deps.c`).

use std::collections::HashMap;

use crate::deps::Depend;
use crate::package::Package;

/// Order packages so dependencies come before packages that depend on them.
pub fn sort_by_deps<T>(items: Vec<T>, pkg_of: impl Fn(&T) -> &Package) -> Vec<T> {
    let n = items.len();
    let by_name: HashMap<String, usize> = items
        .iter()
        .enumerate()
        .map(|(i, it)| (pkg_of(it).name.clone(), i))
        .collect();

    let mut state = vec![0u8; n];
    let mut order = Vec::with_capacity(n);

    fn dfs<T>(
        u: usize,
        items: &[T],
        pkg_of: &impl Fn(&T) -> &Package,
        by_name: &HashMap<String, usize>,
        state: &mut [u8],
        order: &mut Vec<usize>,
    ) {
        if state[u] != 0 {
            return;
        }
        state[u] = 1;
        for dep_str in &pkg_of(&items[u]).depends {
            let dep = Depend::parse(dep_str);
            if let Some(&v) = by_name.get(&dep.name) {
                if state[v] == 0 {
                    dfs(v, items, pkg_of, by_name, state, order);
                }
            } else {
                for (v, cand) in items.iter().enumerate() {
                    if v != u && state[v] == 0 && dep.satisfied_by_pkg(pkg_of(cand)) {
                        dfs(v, items, pkg_of, by_name, state, order);
                    }
                }
            }
        }
        state[u] = 2;
        order.push(u);
    }

    for i in 0..n {
        if state[i] == 0 {
            dfs(i, &items, &pkg_of, &by_name, &mut state, &mut order);
        }
    }

    let mut slots: Vec<Option<T>> = items.into_iter().map(Some).collect();
    order.into_iter().filter_map(|i| slots[i].take()).collect()
}

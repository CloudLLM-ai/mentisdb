//! The dashboard's JavaScript tests may skip on a developer's machine, never in CI.

mod node;

#[test]
fn a_new_enough_node_runs_the_tests_everywhere() {
    for ci in [false, true] {
        assert!(node::usable(Some(node::OLDEST), ci));
        assert!(node::usable(Some(node::OLDEST + 4), ci));
    }
}

#[test]
fn without_it_the_tests_skip_on_a_developers_machine() {
    assert!(!node::usable(None, false));
    assert!(!node::usable(Some(node::OLDEST - 1), false));
}

#[test]
#[should_panic(expected = "found none")]
fn a_missing_node_fails_ci() {
    node::usable(None, true);
}

#[test]
#[should_panic(expected = "or newer")]
fn an_old_node_fails_ci() {
    node::usable(Some(node::OLDEST - 1), true);
}

/// Reads this machine; in CI it fails when the runner has no Node.
#[test]
fn this_machine_is_checked_the_same_way() {
    node::available();
}

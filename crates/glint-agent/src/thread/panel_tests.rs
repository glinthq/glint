use super::*;

#[test]
fn identical_rpc_ids_are_not_the_same_pending_question() {
    let mut thread = Thread::new();
    let request = PermissionRequest {
        tool_name: "AskUserQuestion".into(),
        input: serde_json::json!({"questions":[{"question":"Where?"}]}),
        tool_use_id: None,
        title: None,
        description: None,
        suggestions: Vec::new(),
        agent_id: None,
    };
    // An ACP permission can use any tool title. Only its protocol knows
    // that it is a permission, regardless of its label or arguments.
    thread.ask("1".into(), request.clone(), false);
    let permission = thread.pending_permissions()[0].clone();
    assert!(!permission.is_question());
    thread.permission_resolved("1", false);
    thread.ask("1".into(), request.clone(), true);
    let first = thread.pending_permissions()[0].clone();
    assert!(first.is_question());
    assert!(first.same_request(&thread.pending_permissions()[0]));
    assert!(!first.same_request(&permission));
    thread.permission_resolved("1", true);
    thread.ask("1".into(), request, true);
    assert!(!first.same_request(&thread.pending_permissions()[0]));
}

//! The engine's target is Pulley, so no native code is made and the notarized app needs no JIT
//! entitlement.

use crate::common;

#[test]
fn the_target_is_pulley() {
    let folders = common::folders("the_target_is_pulley", "probe");
    let app = common::App::new();
    let host = common::host(&app, &folders);
    assert!(
        host.runs_on_pulley(),
        "the engine must write Pulley's bytecode, never native code"
    );
}

#![cfg(feature = "dev-tools")]
use unone_engine::EngineRuntime;

#[test]
fn repeated_full_ui_publications_retain_only_the_current_lua_tree() {
    let mut runtime = EngineRuntime::load_source(
        "ui-retention",
        "main.luau",
        r#"
return {start=function()end,update=function(api)
    local children={}
    for i=1,256 do
        children[i]={kind='panel',id='panel-'..i,rect={x=0,y=0,width=100,height=100}}
    end
    api.ui.setRoot({kind='screen',id='screen',node='screen',children=children})
end}
"#,
        None,
    )
    .unwrap();
    for _ in 0..120 {
        runtime.tick().unwrap();
    }
    // mlua/Luau documents that a full cycle may only finish the in-flight GC;
    // a second cycle collects objects that became unreachable in that cycle.
    // Settle explicitly in this diagnostic test, never in the frame loop.
    runtime.memory_sample("settle", true, true).unwrap();
    let baseline =
        runtime.memory_sample("published", true, true).unwrap()["samples"].as_array().unwrap().last().unwrap()["lua_used_after_bytes"]
            .as_u64()
            .unwrap();
    for _ in 0..4 {
        for _ in 0..120 {
            runtime.tick().unwrap();
        }
        runtime.memory_sample("settle", true, true).unwrap();
        runtime.memory_sample("published", true, false).unwrap();
    }
    let report = runtime.memory_report();
    // used_memory counts Luau's 16 KiB small-object pages (lmem.cpp
    // kSmallPageSize = 16360 bytes). Fragmentation after a full GC depends on
    // collection timing: a single round can read some twenty pages high and the
    // next one low again. The defect this guards against, retaining each
    // published tree, grows by megabytes in every 120-tick round, so the lower
    // of the last two rounds tells them apart.
    const PAGE: u64 = 16 * 1024 - 24;
    let published = report["samples"].as_array().unwrap().iter().filter(|sample| sample["label"] == "published");
    let retained: Vec<u64> = published.map(|sample| sample["lua_used_after_bytes"].as_u64().unwrap()).collect();
    let settled = retained[retained.len() - 2..].iter().min().unwrap();
    assert!(*settled <= baseline + 16 * PAGE, "same-phase reachable UI heap grew beyond warmup: {report}");
}

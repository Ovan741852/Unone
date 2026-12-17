//! A project's `particles` limits reach the world its script plays in.
#![cfg(feature = "particle")]

fn load(particles: serde_json::Value, script: &str) -> Result<unone_engine::EngineRuntime, String> {
    let definition: serde_json::Value = serde_json::from_str(include_str!("../../../tests/fixtures/spark.particle.json")).unwrap();
    let mut config = serde_json::json!({"name": "limits", "entry_script": "main.luau", "systems": {"particle": true}});
    if !particles.is_null() {
        config["particles"] = particles;
    }
    let payload = serde_json::json!({"config": config, "script": script, "scene": {"particle_effects": {"spark": definition}}});
    unone_engine::HostProject::parse(payload.to_string().as_bytes())
        .and_then(|project| project.into_runtime(42))
        .map_err(|error| format!("{error:?}"))
}

fn observe(particles: serde_json::Value) -> Result<serde_json::Value, String> {
    let script = r#"return {start = function(api)
        local played, reason = 0, ""
        for _ = 1, 100 do
            local ok, result = pcall(api.particle.play, "spark", {x = 0, y = 0, z = 0})
            if not ok then reason = tostring(result) break end
            played += 1
        end
        api.observation.set("limits", {played = played, reason = reason, stats = api.particle.stats()})
    end, update = function() end}"#;
    let mut runtime = load(particles, script)?;
    runtime.tick().map_err(|error| format!("{error:?}"))?;
    Ok(runtime.semantic_observations()["limits"].clone())
}

#[test]
fn a_declared_limit_replaces_the_default_and_the_other_keeps_it() {
    let undeclared = observe(serde_json::Value::Null).unwrap();
    assert_eq!((&undeclared["stats"]["max_handles"], &undeclared["stats"]["max_particles"]), (&64.into(), &4096.into()));
    let each = undeclared["stats"]["reserved_particles"].as_u64().unwrap() / undeclared["played"].as_u64().unwrap();
    assert_eq!(undeclared["played"], 64.min(4096 / each), "the defaults stay what they were");

    let few = observe(serde_json::json!({"max_handles": 3})).unwrap();
    assert_eq!((&few["played"], &few["stats"]["max_particles"]), (&3.into(), &4096.into()));
    assert!(few["reason"].as_str().unwrap().contains("particles.max_handles"), "{few}");

    let many = observe(serde_json::json!({"max_handles": 100, "max_particles": each * 100})).unwrap();
    assert_eq!((&many["played"], &many["stats"]["active_handles"]), (&100.into(), &100.into()));

    let small = observe(serde_json::json!({"max_particles": each * 2})).unwrap();
    assert_eq!(small["played"], 2);
    assert!(small["reason"].as_str().unwrap().contains("particles.max_particles"), "{small}");
}

#[test]
fn a_batch_over_the_limit_names_it_and_an_unaligned_one_is_invalid() {
    let script = r#"return {start = function(api)
        local function refused(bytes)
            local ok, result = pcall(api.particle.play_batch, "spark", buffer.create(bytes))
            return if ok then "" else tostring(result)
        end
        api.observation.set("refused", {large = refused(12 * 4097), huge = refused(12 * 80000000), odd = refused(13), none = refused(0)})
    end, update = function() end}"#;
    let runtime = load(serde_json::Value::Null, script).unwrap();
    let refused = &runtime.semantic_observations()["refused"];
    for (which, named) in [
        ("large", "PARTICLE_CAPACITY: a batch of 4097 positions"),
        ("huge", "PARTICLE_CAPACITY: a batch of 80000000 positions"),
        ("odd", "PARTICLE_BATCH_INVALID"),
        ("none", "PARTICLE_BATCH_INVALID"),
    ] {
        assert!(refused[which].as_str().unwrap().contains(named), "{which}: {refused}");
    }
}

#[test]
fn the_limits_outlast_a_restored_checkpoint_and_a_script_reload() {
    let script = r#"return {start = function() end, update = function(api)
        api.observation.set("most", api.particle.stats().max_handles)
    end}"#;
    let mut runtime = load(serde_json::json!({"max_handles": 5}), script).unwrap();
    let checkpoint = runtime.checkpoint().unwrap();
    let after = |what: &str, runtime: &mut unone_engine::EngineRuntime| {
        runtime.tick().unwrap();
        assert_eq!(runtime.semantic_observations()["most"], 5, "{what}");
    };
    after("loading", &mut runtime);
    runtime.restore(&checkpoint).unwrap();
    after("a restored checkpoint", &mut runtime);
    runtime.reload_source(format!("-- edited\n{script}")).unwrap();
    after("a script reload", &mut runtime);
    assert!(runtime.reload_source("return nil").is_err());
    after("a failed reload", &mut runtime);
}

#[test]
fn a_zero_or_misspelled_limit_is_refused_at_load() {
    for (limits, named) in [(serde_json::json!({"max_handles": 0}), "nonzero"), (serde_json::json!({"max_handle": 8}), "max_handle")] {
        let error = observe(limits).unwrap_err();
        assert!(error.contains(named), "{error}");
    }
}

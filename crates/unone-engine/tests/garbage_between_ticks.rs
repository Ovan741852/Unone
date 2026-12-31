//! A host collects the scripts' garbage between ticks (docs/decisions/0063-garbage-is-collected-between-ticks.md).
use unone_engine::{EngineRuntime, SourceProject};

const TICKS: usize = 1500;

/// Keeps some megabytes and makes a few hundred kilobytes of garbage a tick, except while `resting`.
const GAME: &str = r#"
    local kept, made, resting = {}, 0, 1400
    return {
        start = function(api)
            for i = 1, 60000 do kept[i] = { i } end
        end,
        update = function(api)
            made += 1
            for i = 1, if made < resting then 4000 else 0 do
                local one = { i + made }
                if i % 50 == 0 then kept[(i * 7919 + made) % 60000 + 1] = one end
            end
            api.observation.set('sum', kept[made % 60000 + 1][1])
        end,
    }
"#;

struct Played {
    most: usize,
    sums: Vec<String>,
    parts: usize,
    at_rest: usize,
}

fn play(between: bool) -> Played {
    let mut runtime = EngineRuntime::load_source_project(SourceProject { source: GAME.into(), ..Default::default() }).unwrap();
    let mut played = Played { most: 0, sums: Vec::new(), parts: 0, at_rest: 0 };
    for tick in 0..TICKS {
        let world = runtime.tick().unwrap();
        played.most = played.most.max(runtime.script_heap().bytes());
        played.sums.push(format!("{:?}", world.observations.get("sum")));
        while between && runtime.script_heap().collect_a_little() {
            played.parts += 1;
            played.at_rest += usize::from(tick >= TICKS - 50);
        }
    }
    played
}

#[test]
fn collecting_between_ticks_keeps_the_heap_smaller_and_changes_nothing_else() {
    let (ticks_alone, between) = (play(false), play(true));
    assert_eq!(ticks_alone.sums, between.sums);
    assert!(between.parts > 100, "it collected in {} parts", between.parts);
    assert!(between.most * 10 < ticks_alone.most * 9, "{} KB at most against {} KB", between.most / 1024, ticks_alone.most / 1024);
    assert_eq!(between.at_rest, 0, "a game that makes no garbage has none collected");
}

use std::collections::BTreeSet;

use naga::{Module, TypeInner};
use unone_engine::ShaderMaterialDefinition;
use unone_shader::{Draw, FxDefines, check, draw_bytes, fx_fragment, fx_vertex, mesh_fragment, mesh_vertex, sprite_vertex};

fn material(value: serde_json::Value) -> ShaderMaterialDefinition {
    serde_json::from_value(value).unwrap()
}

fn offsets(module: &Module) -> Vec<(String, u32)> {
    let block = module.types.iter().find(|(_, t)| t.name.as_deref() == Some("UnoneDraw")).expect("the draw block").1;
    let TypeInner::Struct { members, .. } = &block.inner else { panic!("a block is a struct") };
    members.iter().map(|m| (m.name.clone().unwrap(), m.offset)).collect()
}

#[test]
fn uniforms_are_written_where_the_program_reads_them() {
    let m = material(serde_json::json!({"fragment": "vec4 unoneShade(vec2 uv,vec4 color){return color*a*vec4(b,1.0)*d.x*e.x;}",
        "uniforms": {"a": 1.5, "b": [2, 3, 4], "c": 5, "d": [6, 7], "e": [8, 9, 10, 11], "f": 12}}));
    let bytes = draw_bytes(Draw { alpha_cutoff: -1., ..Default::default() }, Some(&m), |_| None);
    let first = [("a", 1.5f32), ("b", 2.), ("c", 5.), ("d", 6.), ("e", 8.), ("f", 12.)];
    let offsets = offsets(&mesh_fragment("m", Some(&m), false).translate().unwrap());
    for (name, value) in first {
        let at = offsets.iter().find(|(n, _)| n == name).unwrap().1 as usize;
        assert_eq!(f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()), value, "{name} at {at}");
    }
    assert_eq!(bytes.len() % 16, 0);
}

#[test]
fn a_mesh_material_brings_its_vertex_stage_attributes_and_varyings() {
    let m = material(serde_json::json!({
        "vertex": "vec4 unoneVertex(vec3 position,mat4 model){lit=fold.z*trait.x;return unone_projection*unone_view*model*vec4(position+fold,1.0);}",
        "fragment": "vec4 unoneShade(vec2 uv,vec4 color){float grain=fract(sin(dot(gl_FragCoord.xy,vec2(12.9,78.2)))*43758.5);return vec4(color.rgb*lit*grain,color.a);}",
        "attributes": [{"name": "fold", "size": 3}, {"name": "trait", "size": 2}],
        "varyings": [{"name": "lit", "size": 1, "interpolation": "flat"}]}));
    check("paper", &m).unwrap();
    let inputs = &mesh_vertex("paper", Some(&m)).translate().unwrap().entry_points[0].function.arguments.len();
    assert_eq!(*inputs, 3 + 2 + 5);
}

#[test]
fn an_error_names_the_material_and_the_line() {
    let broken = material(serde_json::json!({"fragment": "vec4 unoneShade(vec2 uv,vec4 color){return colour;}"}));
    let error = check("glow", &broken).unwrap_err();
    assert!(error.starts_with("SHADER_COMPILE_FAILED: glow\n") && error.contains("colour"), "{error}");
}

#[test]
fn integer_tables_and_the_copy_a_vertex_belongs_to_translate() {
    let m = material(serde_json::json!({
        "vertex": "vec4 unoneVertex(vec3 position,mat4 model){ivec4 cell=texelFetch(heights,ivec2(0,unone_copy),0);
            position.y+=float(cell.r>>2)+texelFetch(places,ivec2(1,unone_copy),0).x;
            return unone_projection*unone_view*model*vec4(position,1.0);}",
        "fragment": "vec4 unoneShade(vec2 uv,vec4 color){ivec2 size=textureSize(heights,0);
            return color*float(texture(heights,uv).r+textureLod(heights,uv,0.0).g+size.x);}",
        "samplers": {"heights": {"type": "int"}, "places": {}}}));
    check("land", &m).unwrap();
}

#[test]
fn a_mesh_material_reads_its_samplers_in_both_stages() {
    let m = material(serde_json::json!({
        "vertex": "vec4 unoneVertex(vec3 position,mat4 model){float h=texture( heights , position.xy).r
            +textureLod(heights,position.xy,0.0).g;
            return unone_projection*unone_view*model*vec4(position.x,h,position.z,1.0);}",
        "fragment": "vec3 lace(vec2 p){return textureGrad(foam,fract(p),dFdx(p),dFdy(p)).rgb;}
            vec4 unoneShade(vec2 uv,vec4 color){vec2 size=vec2(textureSize(foam,0));
            return vec4(lace(uv)+texture2D(foam,uv).rgb*texelFetch(foam,ivec2(uv*size),0).a,color.a);}",
        "samplers": {"foam": {"source": {"asset": "texture://foam"}}, "heights": {}}}));
    check("sea", &m).unwrap();
    // In the order of their names: a picture and a way to read it each, then the rows.
    let fragment = mesh_fragment("sea", Some(&m), false).translate().unwrap();
    let mut bound: Vec<u32> =
        fragment.global_variables.iter().filter_map(|(_, v)| v.binding.filter(|b| b.group == 3).map(|b| b.binding)).collect();
    bound.sort_unstable();
    assert_eq!(bound, [0, 1, 2, 3, unone_shader::SAMPLER_ROWS]);
}

/// GLSL ES hands a sampler to a function; an author who writes for the Web does too.
#[test]
fn a_function_may_take_a_sampler() {
    let m = material(serde_json::json!({
        "vertex": "float high(sampler2D map,vec2 at){return texture(map,at).r+textureLod(map,at,1.0).g;}
            int step(highp isampler2D table,int i){return texelFetch(table,ivec2(i,0),0).r+textureSize(table,0).x+texture(table,vec2(0.5)).g;}
            vec4 unoneVertex(vec3 position,mat4 model){float h=high(heights,position.xy)+float(step(cells,2));
            return unone_projection*unone_view*model*vec4(position.x,h,position.z,1.0);}",
        "fragment": "vec3 cell(const in sampler2D s, vec2 u, float n); // cell(floors, a sampler2D
            vec3 cell(const in sampler2D s, vec2 u, float n) { vec2 size = vec2(textureSize(s, 0));
              return textureGrad(s, fract(u) + n, dFdx(u), dFdy(u)).rgb + texelFetch( s , ivec2(u * size), 0).rgb; }
            vec3 twice(vec2 u, sampler2D a, lowp sampler2D b) { return cell(a, u, 1.0) + cell(b, vec2(max(u.x, u.y), 0.0), 2.0) + texture2D(walls, u).rgb; }
            float plain(float walls) { return walls * 2.0; }
            vec4 unoneShade(vec2 uv, vec4 color) { vec4 floors_ = color; /* , ) */
              vec3 c = twice(uv, floors, /* the second, ( */ walls) + cell(floors, twice(uv, walls, walls).xy, plain(uv.x));
              return vec4(c * floors_.rgb, texture(floors, uv).a); }",
        "samplers": {"floors": {}, "walls": {}, "heights": {}, "cells": {"type": "int"}}}));
    check("room", &m).unwrap();
}

/// A name means what the function was handed, not the material's sampler of that name.
#[test]
fn a_parameter_hides_the_sampler_of_its_name() {
    let m = material(serde_json::json!({"fragment": "ivec4 one(isampler2D a,ivec2 p){return texelFetch(a,p,0);}
        vec4 two(sampler2D b,vec2 uv){return texture(b,uv);}
        vec4 unoneShade(vec2 uv,vec4 color){return two(a,uv)*float(one(b,ivec2(uv)).r)+texture(a,uv);}",
        "samplers": {"a": {}, "b": {"type": "int"}}}));
    check("swap", &m).unwrap();
}

#[test]
fn a_sampler_in_the_wrong_place_is_still_an_error() {
    let broken = material(serde_json::json!({"fragment": "float n(sampler2D s,vec2 u){return texture(s,u).r;}
        vec4 unoneShade(vec2 uv,vec4 color){return color*n(uv,uv);}", "samplers": {"foam": {}}}));
    assert!(check("glow", &broken).unwrap_err().starts_with("SHADER_COMPILE_FAILED: glow\n"));
}

#[test]
fn an_effect_material_may_read_the_piece() {
    let m = material(serde_json::json!({"fragment":
        "vec4 unoneShade(vec2 uv,vec4 color){return vec4(color.rgb,color.a*fx_u*fxParam(2)*smoothstep(0.0,fx_end,fx_age));}"}));
    fx_fragment("trail", Some(&m), false).unwrap().translate().unwrap();
    check("trail", &m).unwrap();
    fx_fragment("fx", None, false).unwrap().translate().unwrap();
}

/// Every shape with every path, plane and flag it can have.
#[test]
fn every_part_program_translates() {
    let mut seen = BTreeSet::new();
    let flags =
        |shape: u32| -> &[u32] { [&[0u32, 1, 2, 8, 10, 64][..], &[0, 1, 4, 64], &[0, 4], &[0, 1, 16, 48, 64, 80, 112]][shape as usize] };
    for shape in 0..4u32 {
        for plane in 0..3 {
            for path in 0..6 {
                for &flag in flags(shape) {
                    let header = [shape, 1, 8, flag, plane, 0, 0, 0, path, 1, plane, 1].map(|n| n as f32);
                    let defines = FxDefines::new(&header);
                    fx_vertex(defines).translate().map(drop).unwrap_or_else(|e| panic!("{defines:?}: {}", &e[..e.len().min(900)]));
                    seen.insert(defines);
                }
            }
        }
    }
    assert_eq!(seen.len(), 3 * 6 * 19);
    sprite_vertex().translate().unwrap();
}

// A shader material reaches the renderer as one definition. What its program is built from hardly ever changes, while a
// game may set its uniform values in every tick, so the two cross apart (the tables `shader_materials` and
// `shader_uniforms` of world-tables.mjs) and meet again here. Whoever works on the program alone asks for the
// declaration, which stays the same object while only values change.
import {keepTable} from './world-tables.mjs';
const declarations=new WeakMap();
const NO_VALUES=Object.freeze({});
/** The definition without its values, or undefined for one that did not come apart. */
export const declarationOf=definition=>declarations.get(definition);
/** What stays the same object while only values of these materials change; materials that came whole are that themselves. */
export const declarationsOf=materials=>declarations.get(materials)??materials;
/** Whether meshes with this material show both sides, once for each way it says they are drawn (docs/shader-materials.md); null for
 * a material that says nothing about how it is drawn. The blend is no part of a program here. */
export function declaredSides({blend,double_sided:own=false,also_drawn=[],on_sprites=false}){
  if(blend===undefined)return on_sprites?[]:null;
  return [...new Set([own,...also_drawn.map(look=>look.double_sided??own)])];
}
/** Joins the two frozen tables. A definition of which neither part changed stays the same object, and so does the table. */
export function createMaterialJoin(){
  let last=null;
  function definition(declaration,uniforms,prior){
    if(prior&&declarations.get(prior)===declaration&&prior.uniforms===uniforms)return prior;
    const whole=Object.freeze({...declaration,uniforms});declarations.set(whole,declaration);return whole;
  }
  return (declared,values)=>{
    if(last?.declared===declared&&last.values===values)return last.table;
    const table=keepTable(Object.freeze(Object.fromEntries(Object.entries(declared).map(([id,declaration])=>
      [id,definition(declaration,values?.[id]??NO_VALUES,last?.table[id])]))));
    declarations.set(table,declared);last={declared,values,table};return table;
  };
}

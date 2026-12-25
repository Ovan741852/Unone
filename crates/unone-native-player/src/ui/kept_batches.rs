//! Kept image batches (`api.ui.imageBatch.define`) written out as quads of their own, so that every batch is drawn alike.
use std::{borrow::Cow, collections::BTreeMap, sync::Arc};

use unone_engine::{UiImageBatchResource, UiImageQuad, UiImageTransform, UiNode, UiTree};

pub(crate) type Contents = BTreeMap<String, UiImageBatchResource>;

/// `tree` with the content and the transform of every batch in its quads; the tree itself when no batch has either.
pub(super) fn written_out<'a>(tree: &'a UiTree, contents: &Contents) -> Cow<'a, UiTree> {
    if !tree.children.iter().any(is_kept) {
        return Cow::Borrowed(tree);
    }
    let mut tree = tree.clone();
    tree.children.iter_mut().for_each(|node| write_out(node, contents));
    Cow::Owned(tree)
}

fn is_kept(node: &UiNode) -> bool {
    match node {
        UiNode::ImageBatch { content, transform, .. } => content.is_some() || transform.is_some(),
        node => node.children().iter().any(is_kept),
    }
}

fn write_out(node: &mut UiNode, contents: &Contents) {
    match node {
        UiNode::ImageBatch { quads, content, transform, .. } => {
            // The engine publishes no tree that names a content it does not have.
            let kept = content.take().and_then(|id| contents.get(&id)).map(|resource| resource.quads().to_vec());
            if let Some(kept) = kept {
                *quads = kept;
            }
            if let Some(place) = transform.take() {
                quads.iter_mut().for_each(|quad| turn(quad, &place));
            }
        }
        UiNode::Component { children, .. } | UiNode::ScrollView { children, .. } if children.iter().any(is_kept) => {
            Arc::make_mut(children).iter_mut().for_each(|node| write_out(node, contents));
        }
        _ => {}
    }
}

/// Puts `quad` where `place` puts the batch: after its own transform.
fn turn(quad: &mut UiImageQuad, place: &UiImageTransform) {
    let own = quad.transform.unwrap_or_default();
    let (a, b) = (place.a * own.a + place.c * own.b, place.b * own.a + place.d * own.b);
    let (c, d) = (place.a * own.c + place.c * own.d, place.b * own.c + place.d * own.d);
    let (tx, ty) = place.point(own.tx, own.ty);
    quad.transform = Some(UiImageTransform { a, b, c, d, tx, ty });
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "return {start=function(api)
        api.ui.imageBatch.define('seal',{bounds={x=0,y=0,width=10,height=20},quads={
            {asset='texture://a',rect={x=0,y=0,width=10,height=20},opacity=0.5},
            {asset='texture://b',rect={x=0,y=0,width=1,height=1},transform={a=4,b=0,c=0,d=8,tx=2,ty=3}}}})
        api.ui.setRoot({kind='screen',id='s',node='s',children={
            {kind='component',id='group',component='group',rect={x=0,y=0,width=100,height=100},children={
                {kind='image_batch',id='turned',rect={x=0,y=0,width=100,height=100},content='seal',transform={a=0,b=2,c=-1,d=0,tx=50,ty=10}}}},
            {kind='image_batch',id='as-it-is',rect={x=0,y=0,width=100,height=100},content='seal'},
            {kind='panel',id='panel',rect={x=0,y=0,width=1,height=1}}}})
        end,update=function()end}";

    #[test]
    fn a_kept_batch_becomes_quads_placed_by_both_transforms() {
        let runtime = unone_engine::EngineRuntime::load_source("kept", "main.luau", SOURCE, None).unwrap();
        let world = runtime.observe();
        let tree = world.ui.as_deref().unwrap();
        let out = written_out(tree, &world.ui_image_batches);
        let quads = |node: &UiNode| match node {
            UiNode::ImageBatch { quads, content: None, transform: None, .. } => quads.clone(),
            other => panic!("{other:?}"),
        };
        let turned = quads(&out.children[0].children()[0]);
        assert_eq!((turned[0].asset.as_str(), turned[0].opacity), ("texture://a", Some(0.5)));
        // A corner goes through the quad's own transform first, then through the batch's.
        let corner = |quad: &UiImageQuad, x, y| quad.transform.unwrap().point(x, y);
        assert_eq!((corner(&turned[0], 0., 0.), corner(&turned[0], 10., 20.)), ((50., 10.), (30., 30.)));
        assert_eq!((corner(&turned[1], 0., 0.), corner(&turned[1], 1., 1.)), ((47., 14.), (39., 22.)));
        let plain = quads(&out.children[1]);
        assert_eq!(plain, world.ui_image_batches["seal"].quads());
        assert!(matches!(written_out(&out, &Contents::new()), Cow::Borrowed(_)), "nothing left to write out");
    }
}

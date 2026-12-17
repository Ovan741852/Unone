# 0057: The texture limit counts only images that are off screen

Status: implemented. Replaces the policy of [0052](0052-unified-sprite-texture-cache.md);
its single owner registry stays.

`texture_cache` had a byte limit, an entry limit, an age and per-image ages, and all of
them counted images on screen. Those can never be dropped, so the limit was really two
numbers in one: what a scene shows, which no setting can lower, plus what is left for images
that may return. A scene over the limit kept nothing that left the screen and uploaded it
again on return, 2 to 12 ms each; a light scene kept far more than anyone chose. Authors
answered by raising the limit above whatever they measured, so it limited nothing, and by
giving single images shorter ages to make up for it.

What an author decides is one thing: the memory spent on images that are not on screen. So
that is the only setting, `max_idle_bytes`. Age needs no setting: memory inside the limit
costs nothing to keep, and the oldest go first when it runs out. A count needs none either:
a small image costs its bytes.

The warning follows the same rule. "The images on screen exceed the limit" was not a
fault; the cost is an image that was dropped and wanted again, so the registry counts those
(`reloaded`) and the development player warns when it keeps happening.

The old names are refused, not translated: no number of theirs means the new one.

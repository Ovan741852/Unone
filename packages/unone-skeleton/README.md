# @unone/skeleton 0.1.0

Official SDK-bundled pure Luau bones for UI artwork, exposed as
`api.ui.skeleton`. It reads skeleton JSON in the Spine format (bones, slots,
region attachments, skins, animations) and writes `image_batch` quads that the
official Web and native players draw. Declare the exact version in
`runtime_packages`; nothing is downloaded.

See [the contract, an example and the limits](../../docs/skeleton-animation.md).
`game api search skeleton`, `game api search 骨架` and
`game api describe ui.skeleton.create` discover the same API.

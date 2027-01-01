# 0070: The picture budget never refuses what is needed

Status: implemented in the native player (`asset_groups.rs`, `render/away.rs`) and the Web player (`web/shared/image-broker.js`).

## The gap

A game asks for groups of pictures in two ways: `load`, for the page it is about to show, and `preload`, for one that may come.
Both hosts counted them alike against the plan's budget, a number each game writes down for itself (64 MiB unless it says
otherwise), and refused the group that went over it. A page that waits for a refused group waits for good.

It happened. One monster's picture lay in the pack of a game's fights, 58 MB, and the book of monsters asked for it on page 9.
With the book open that came to more than the game's 256 MB, and its curtain stayed shut until the game gave up waiting, after
twelve seconds. The pictures would have fitted into the phone's memory.

What a mesh, a sprite or the interface draws with was never refused: it is loaded when it is drawn. Only asking for it in time was.

## What others do

- Unity's [mipmap streaming](https://docs.unity3d.com/2022.2/Documentation/Manual/TextureStreaming) has a memory budget. Over it,
  textures keep fewer of their large levels; those that do not stream are loaded in full, budget or not.
- Unreal's [texture streaming](https://dev.epicgames.com/documentation/en-us/unreal-engine/texture-streaming-configuration-in-unreal-engine)
  lowers the levels of textures until they fit its pool.
- Unity's [Addressables](https://docs.unity3d.com/Packages/com.unity.addressables@2.2/manual/MemoryManagement.html) have no budget. A
  bundle stays while anything in it is used.

None of them lets a page wait for a picture it will not get.

## Decision

- **A group held by `load` is loaded whatever the budget says.** So are the startup groups.
- **The budget limits what is got ready ahead.** A `preload` that does not fit is refused, as before.
- **What was got ready ahead gives way.** When a needed group goes over the budget, groups held by `preload` only are let go until
  it fits. Their status says `error` with `IMAGE_ASSET_GROUP_BUDGET`; asking for one by `load` loads it, without a retry.
- **Needed groups are loaded before those got ready ahead.**
- The export still warns of a scene that is over the budget by itself (`SCENE_OVER_BUDGET`), and the native report says by how
  much the pictures are over it (`sprite_resources.groups.over_budget_bytes`).

- **When the system is short of memory, what the game does not show goes.** A host that is told so calls
  `unone_player_offer_pictures` ([0066](0066-a-game-in-the-background-keeps-its-pictures.md)) while the game is played: groups
  held by `preload` (`IMAGE_ASSET_GROUP_MEMORY`), textures nothing draws with (up to 64 MB are kept otherwise) and pictures of
  pages before (up to 96 MB). Each is loaded when it is shown again. A browser does not tell a page about its memory.

## What was measured

The native player on an M4. The game above, as it was released, its book paged through to page 9:

| | Before | Now |
| --- | --- | --- |
| The longest wait | 710 frames | 40 frames |
| Groups refused | 1 | 0 |
| Pictures over the budget | | 30 MB |

Six games, some while into each, as the system is short of memory (`UNONE_AWAY=short`, [profiling](../profiling.md)), at 2556x1180:

| Game | On the GPU | A frame later | That frame |
| --- | --- | --- | --- |
| lantern-brawl | 454 MB | 390 MB | 5.1 ms |
| sea-fortress | 125 MB | 102 MB | 4.9 ms |
| smash-circuit | 170 MB | 141 MB | 4.9 ms |
| stair-buddies | 136 MB | 53 MB | 10.1 ms |
| clap-track | 148 MB | 129 MB | 6.8 ms |
| yes-sir | 224 MB | 217 MB | 8.7 ms |

## What is left

A budget written down by each game, the same for every device, is a guess. It costs little now: a wrong one gets less ready
ahead. Smaller pictures on a phone that is still short of memory are not done: no game needed them so far.

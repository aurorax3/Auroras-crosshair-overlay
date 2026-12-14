# HudSight investigation notes

The supplied `HudSightApp.exe` belongs to an installation with separate x86 and
x64 hook helpers and a Vulkan layer. The installed `locale/en-US.txt` describes
an in-game mode that intercepts DirectX, OpenGL, or Vulkan and draws inside the
game process. This is a product description, not a runtime observation.

REA static export evidence `ev_2ae0d01e0581dd6e6dfa7f27e19c7900c5cb7b4917536ab813029cde12e13b13`
identifies `GameHookInit` and `procHookGetMessage` in `hooks/hudsight64.dll`.
Evidence `ev_cbf2055d7acefcd9f9c0df0ee7b40a459a58ebc72b42948f5147f8fdccc303d5`
identifies `GetVulkanLayerAPI` and `HudSightLayer_Negotiate` in its Vulkan DLL.
Its Vulkan manifest declares a global layer. These exports and strings do not
establish the exact DirectX control flow or prove observed runtime behavior.
No decompiler provider was available for deeper analysis. The saved REA export
records are in `d3d11-test/hudsight-rea-evidence.json`.

The implementation in `ingame` is an independent Direct3D 11 design built on
hudhook. It does not use or copy HudSight's binaries or implementation.

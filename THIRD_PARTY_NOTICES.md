# Third-Party Notices

Nocturne is an original from-scratch Rust game engine. Portions of the procedural shader
standard library, shader authoring workflow and volumetric atmosphere technique were adapted
from the following MIT-licensed open-source projects. Their licence notices are reproduced
below as required by the MIT License.

## gokayfem/shader-skills

- Source: https://github.com/gokayfem/shader-skills (MIT License)
- Used for: WGSL ports of the hash/noise, SDF and color/fog utility functions in
  `crates/nocturne_render/src/shaders/lib/` (`hash_noise.wgsl`, `sdf.wgsl`, `color_fog.wgsl`),
  the shader verification methodology behind `crates/nocturne_render/tests/shader_stdlib.rs`,
  the workflow conventions summarized in `docs/SHADER_SKILL.md`, and the half-resolution
  depth-aware volumetric light-shaft technique (`W_RAYS`, `W_RBLUR` and depth-aware upsample
  from `worlds/dive/source/src/shaders.js`) implemented in `shaders/shafts.wgsl` and
  `passes/shafts.rs`.

```
MIT License

Copyright (c) 2026 gokayfem

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## gokayfem/glsl-studies

- Source: https://github.com/gokayfem/glsl-studies (MIT License)
- Used for: procedural PBR material recipes adapted in
  `nocturne_procgen::texgen::materials` (masonry, plaster, timber, metals, cloth, cobbles,
  snow/ice surfaces).

```
MIT License

Copyright (c) 2026 Gökay Aydoğan

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## rapier3d / parry3d / nalgebra / simba (Dimforge)

- Sources: https://github.com/dimforge/rapier, https://github.com/dimforge/parry,
  https://github.com/dimforge/nalgebra, https://github.com/dimforge/simba
- Crates: `rapier3d` 0.36.1 (`crates/nocturne_physics`), `parry3d` 0.31.1, `nalgebra` 0.35.0,
  `simba` 0.10.x, plus their transitive dependency `glamx` (MIT OR Apache-2.0).
- Used for: the private rigid-body physics backend (collision detection, contact/joint solver,
  scene queries) inside `crates/nocturne_physics`. These crates are compile-time/runtime dependencies
  only; their types are not exposed in `nocturne_physics`'s public API.
- License: Apache License, Version 2.0 (Copyright (c) Dimforge and contributors).

Licensed under the Apache License, Version 2.0 (the "License"); you may not use these files except in
compliance with the License. You may obtain a copy of the License at

    http://www.apache.org/licenses/LICENSE-2.0

Unless required by applicable law or agreed to in writing, software distributed under the License is
distributed on an "AS IS" BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or
implied. See the License for the specific language governing permissions and limitations under the
License.

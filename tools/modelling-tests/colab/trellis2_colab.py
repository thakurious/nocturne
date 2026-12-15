# UNTESTED -- written from TRELLIS.2's README only, never run. Paste into a
# Google Colab cell. Requires an A100 (24GB+ VRAM; an L4's 24GB is the
# documented minimum for the 512^3 tier only -- use A100 for 1024^3+) Colab
# GPU runtime (Runtime > Change runtime type > A100 GPU). Expected time per
# asset, from the README's own H100 numbers (an A100 will be somewhat
# slower): ~3s at 512^3, ~17s at 1024^3, ~60s at 1536^3, PLUS several
# minutes of one-time environment setup (conda env + compiling nvdiffrast/
# flash-attn/cumesh/flexgemm extensions) the first time this cell runs in a
# fresh Colab session.
#
# This was authored by reading TRELLIS.2's README (github.com/microsoft/
# TRELLIS.2) as text; it was NOT executed, because this machine has no
# NVIDIA GPU. Review every line before running it against a real GPU quota.

# --- Cell 1: environment setup (one-time per Colab session, several minutes) ---
# !git clone -b main https://github.com/microsoft/TRELLIS.2.git --recursive
# %cd TRELLIS.2
# !. ./setup.sh --new-env --basic --flash-attn --nvdiffrast --nvdiffrec --cumesh --o-voxel --flexgemm

# --- Cell 2: run one image through the model ---
"""
import os
os.environ.setdefault("ATTN_BACKEND", "flash-attn")  # README default on A100/H100

from PIL import Image
from trellis2.pipelines import Trellis2ImageTo3DPipeline   # name per README's pipeline module; verify against the repo's actual API before running

pipeline = Trellis2ImageTo3DPipeline.from_pretrained("microsoft/TRELLIS.2-4B")
pipeline.cuda()

# Use a CC0/your-own reference image only -- never a photo of a real
# product or person, per this project's licence rules.
input_image = Image.open("/content/reference.png").convert("RGB")

outputs = pipeline.run(
    input_image,
    seed=1,
    # resolution tier: 512 is the fast/cheap tier the README recommends
    # starting with; raise to 1024/1536 only once 512 looks right.
)

# outputs is expected (per README) to include a mesh with base colour,
# roughness, metallic and opacity -- i.e. full PBR, not shape-only.
outputs["mesh"][0].export("/content/output.glb")
"""

# --- Cell 3: download the result ---
"""
from google.colab import files
files.download("/content/output.glb")
"""

# Minutes-per-asset estimate for planning: ~1-2 minutes of actual GPU
# compute at the 512^3 tier (generous margin over the README's ~3s core
# inference, to cover model loading and image preprocessing), PLUS a
# roughly 5-15 minute one-time environment setup per fresh Colab session
# (compiling flash-attn/nvdiffrast/cumesh/flexgemm from source is the slow
# part, not inference). This estimate is read off the README's stated
# build steps, not measured.

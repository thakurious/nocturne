# UNTESTED -- written from PartCrafter's README only, never run. Paste into
# a Google Colab cell. Requires a CUDA GPU with at least 8GB VRAM (the
# README's stated minimum; it was developed/tested on NVIDIA H20 GPUs,
# which Colab does not offer -- an L4 (24GB) or even a T4 (16GB) should
# comfortably clear the 8GB floor, but neither was the tested hardware, so
# treat the first run as a shakeout). The README states no inference-time
# figure at all, so no per-asset minute estimate can be taken from it; the
# placeholder below is a guess, not a documented number.
#
# This was authored by reading PartCrafter's README (github.com/wgsxm/
# PartCrafter) as text; it was NOT executed, because this machine has no
# NVIDIA GPU. Review every line before running it against a real GPU quota.

# --- Cell 1: environment setup (one-time per Colab session) ---
# !pip install torch==2.5.1 torchvision==0.20.1 torchaudio==2.5.1 --index-url https://download.pytorch.org/whl/cu124
# !git clone https://github.com/wgsxm/PartCrafter.git
# %cd PartCrafter
# !bash settings/setup.sh
# # Colab runs as root, so the README's "without root access" conda step
# # for libegl/libglu/pyopengl should not be needed; if settings/setup.sh
# # does not already provide EGL/GLU, install the Ubuntu packages instead:
# !apt-get install -y libegl1 libglu1-mesa

# --- Cell 2: run one image through the model ---
"""
from PIL import Image
# Exact import path/class name not confirmed against the repo source --
# the README documents usage at a high level only. Check
# PartCrafter/inference.py or PartCrafter/scripts/ for the real entry point
# before running, and adjust this import accordingly.
from partcrafter.pipeline import PartCrafterPipeline   # placeholder name, verify before running

pipeline = PartCrafterPipeline.from_pretrained("wgsxm/PartCrafter")  # placeholder model id, verify before running
pipeline.cuda()

# Use a CC0/your-own reference image only -- never a photo of a real
# product or person. PartCrafter is trained on Objaverse renders, so the
# README recommends a style-transfer step for real photographs; skip that
# here and just use a clean synthetic render as input.
input_image = Image.open("/content/reference.png").convert("RGB")

outputs = pipeline.run(
    input_image,
    num_parts=4,  # README's headline feature: several separate meshes from one image/pass
    seed=1,
)

for i, part_mesh in enumerate(outputs["meshes"]):
    part_mesh.export(f"/content/part_{i}.glb")
"""

# --- Cell 3: download the results ---
"""
from google.colab import files
import glob
for f in glob.glob("/content/part_*.glb"):
    files.download(f)
"""

# Minutes-per-asset estimate: NOT in the README. A rough placeholder of
# 2-5 minutes per asset is offered only as a planning guess (multi-part
# diffusion-style generation is usually slower than single-mesh TRELLIS.2
# at a comparable resolution) -- treat this number as unverified until a
# real Colab run reports actual wall time.

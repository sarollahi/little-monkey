import hashlib
import importlib.util
import io
import sys
import tarfile
import tempfile
import types
import unittest
from pathlib import Path
from unittest import mock


SCRIPT = Path(__file__).with_name("studio-tool-face-swap.py")
LAUNCHER = Path(__file__).with_name("studio-tool-face-swap")
SPEC = importlib.util.spec_from_file_location("studio_tool_face_swap", SCRIPT)
assert SPEC and SPEC.loader
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)

# The pinned CodeFormer source in small: what matters is what its files import.
NOT_TO_IMPORT = "raise ImportError('only the network may be imported')\n"
CODEFORMER_SOURCE = {
    "basicsr/__init__.py": NOT_TO_IMPORT,
    "basicsr/archs/__init__.py": NOT_TO_IMPORT,
    "basicsr/archs/arcface_arch.py": NOT_TO_IMPORT,
    "basicsr/utils/__init__.py": "def get_root_logger(): pass\n",
    "basicsr/archs/vqgan_arch.py": (
        "import torch\n"
        "from basicsr.utils import get_root_logger\n"
        "@torch.jit.script\n"
        "def swish(x): return x * 2\n"
    ),
    "basicsr/archs/codeformer_arch.py": (
        "from basicsr.archs.vqgan_arch import *\n"
        "class CodeFormer:\n"
        "    def __init__(self, **options): self.options = options\n"
        "    def load_state_dict(self, state): self.state = state\n"
        "    def to(self, device): self.device = device\n"
        "    def eval(self): self.activated = swish(21)\n"
    ),
    "inference_codeformer.py": NOT_TO_IMPORT,
}


def fake_torch(**jit):
    torch = types.ModuleType("torch")
    torch.jit = types.SimpleNamespace(**jit)
    torch.load = lambda path, **_: {"params_ema": Path(path).read_text(encoding="utf-8")}
    return torch


def codeformer_archive():
    archive = io.BytesIO()
    with tarfile.open(fileobj=archive, mode="w:gz") as bundle:
        for name, text in CODEFORMER_SOURCE.items():
            member = tarfile.TarInfo(f"CodeFormer-0.1.0/{name}")
            member.size = len(text.encode())
            bundle.addfile(member, io.BytesIO(text.encode()))
    return archive.getvalue()


class CodeFormerLoadingTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.data = Path(temporary.name)
        # Whatever gets imported from that source is gone again after each test.
        modules = mock.patch.dict(sys.modules)
        modules.start()
        self.addCleanup(modules.stop)
        environment = {"LITTLE_MONKEY_STUDIO_TOOL_DATA_DIR": str(self.data), "FACE_SWAP_PROVIDER": "cpu"}
        cleared = {
            name: value
            for name, value in MODULE.os.environ.items()
            if not name.startswith(("FACE_SWAP_", "INSIGHTFACE_"))
        }
        variables = mock.patch.dict(MODULE.os.environ, {**cleared, **environment}, clear=True)
        variables.start()
        self.addCleanup(variables.stop)

    def install_torch(self, torch):
        sys.modules["torch"] = torch
        sys.modules["onnxruntime"] = types.SimpleNamespace(
            get_available_providers=lambda: ["CPUExecutionProvider"]
        )

    def load_with_downloads(self):
        """What the launcher starts: nothing is there yet, so all of it is downloaded."""
        downloads = {
            MODULE.CODEFORMER_SOURCE_DOWNLOAD["url"]: codeformer_archive(),
            MODULE.CODEFORMER_MODEL_DOWNLOAD["url"]: b"weights",
        }
        pinned = {
            "CODEFORMER_SOURCE_DOWNLOAD": MODULE.CODEFORMER_SOURCE_DOWNLOAD["url"],
            "CODEFORMER_MODEL_DOWNLOAD": MODULE.CODEFORMER_MODEL_DOWNLOAD["url"],
        }
        fetched = []

        def urlopen(request, timeout):
            fetched.append(request.full_url)
            response = io.BytesIO(downloads[request.full_url])
            response.headers = {}
            return response

        runtime = MODULE.FaceSwapRuntime()
        with mock.patch.object(MODULE.urllib.request, "urlopen", urlopen), mock.patch.multiple(
            MODULE,
            **{
                name: {"url": url, "sha256": hashlib.sha256(downloads[url]).hexdigest()}
                for name, url in pinned.items()
            },
        ):
            runtime._load_codeformer()
        return runtime._codeformer, fetched

    def test_codeformer_loads_from_what_the_launcher_downloads(self):
        self.install_torch(fake_torch(script=lambda function: function))
        network, fetched = self.load_with_downloads()
        self.assertEqual(network.options["codebook_size"], 1024)
        self.assertEqual(network.state, "weights")
        self.assertEqual(network.device, "cpu")
        self.assertEqual(network.activated, 42)
        self.assertEqual(len(fetched), 2)

        with self.subTest("the next start finds both"):
            network, fetched = self.load_with_downloads()
            self.assertEqual(network.activated, 42)
            self.assertEqual(fetched, [])

    def test_codeformer_loads_with_a_pytorch_that_has_no_script_compiler(self):
        torch = fake_torch()
        self.install_torch(torch)
        network, _ = self.load_with_downloads()
        self.assertEqual(network.activated, 42)
        # Other packages ask PyTorch for it too, and have to get the true answer.
        self.assertFalse(hasattr(torch.jit, "script"))

    def test_the_script_compiler_is_used_where_there_is_one(self):
        compiled = []
        script = lambda function: compiled.append(function.__name__) or function
        torch = fake_torch(script=script)
        self.install_torch(torch)
        self.load_with_downloads()
        self.assertEqual(compiled, ["swish"])
        self.assertIs(torch.jit.script, script)

    def test_a_source_that_cannot_be_imported_is_reported(self):
        self.install_torch(fake_torch())
        broken = {**CODEFORMER_SOURCE, "basicsr/archs/codeformer_arch.py": "import not_there\n"}
        with mock.patch.dict(CODEFORMER_SOURCE, broken):
            with self.assertRaisesRegex(MODULE.ToolError, "CodeFormer could not be loaded.*not_there"):
                self.load_with_downloads()


class FaceSwapToolContractTests(unittest.TestCase):
    def test_launcher_bootstraps_and_caches_python_dependencies(self):
        launcher = LAUNCHER.read_text(encoding="utf-8")
        self.assertIn('"$SYSTEM_PYTHON" -m venv "$VENV"', launcher)
        self.assertIn('"$PYTHON" -m pip install', launcher)
        self.assertIn('STAMP="$VENV/.requirements.sha256"', launcher)
        self.assertIn("LITTLE_MONKEY_STUDIO_TOOL_DATA_DIR", launcher)
        self.assertNotIn("$SCRIPT_DIR/.face-swap-venv", launcher)

    def test_manifest_declares_the_studio_face_swap_inputs(self):
        self.assertEqual(MODULE.MANIFEST["schemaVersion"], 1)
        self.assertEqual(MODULE.MANIFEST["id"], "ghost-face-swap-local")
        self.assertFalse(MODULE.MANIFEST["licenseNotice"]["commercialUseAllowed"])
        self.assertIn("non-commercial", MODULE.MANIFEST["licenseNotice"]["title"].lower())
        self.assertEqual(
            [input_["key"] for input_ in MODULE.MANIFEST["inputs"]],
            [
                "source",
                "target",
                "face_swap_model",
                "restorer",
                "codeformer_weight",
                "license_acknowledged",
                "source_face_index",
                "target_face_index",
                "swap_all",
                "face_swap_weight",
            ],
        )

    def test_loopback_guard_rejects_public_bindings(self):
        with self.assertRaises(MODULE.ToolError):
            MODULE.ensure_loopback("0.0.0.0")

    def test_face_index_validation_is_whole_number_only(self):
        self.assertEqual(MODULE.FaceSwapRuntime._index(2, "Face"), 2)
        with self.assertRaises(MODULE.ToolError):
            MODULE.FaceSwapRuntime._index(1.5, "Face")
        with self.assertRaises(MODULE.ToolError):
            MODULE.FaceSwapRuntime._index(True, "Face")

    def test_face_analysis_pack_requires_downloads_to_be_present(self):
        with self.subTest("missing pack"):
            with self.assertRaises(MODULE.ToolError):
                MODULE.require_face_analysis_models(Path("/tmp/does-not-exist"), "buffalo_l")

    def test_public_model_downloads_are_pinned_and_https_only(self):
        downloads = [
            *MODULE.MODEL_DOWNLOADS.values(),
            MODULE.CODEFORMER_SOURCE_DOWNLOAD,
            MODULE.CODEFORMER_MODEL_DOWNLOAD,
        ]
        self.assertTrue(all(item["url"].startswith("https://") for item in downloads))
        self.assertTrue(all(len(item["sha256"]) == 64 for item in downloads))
        self.assertEqual(MODULE.CODEFORMER_MODEL_DOWNLOAD["url"].split("/")[-1], "codeformer.pth")

    def test_archive_path_guard_rejects_traversal(self):
        with self.assertRaises(MODULE.ToolError):
            MODULE._safe_archive_path(Path("/tmp/models"), "../../outside")

    def test_ghost_weight_validation(self):
        self.assertEqual(MODULE.FaceSwapRuntime._weight(0.5), 0.5)
        with self.assertRaises(MODULE.ToolError):
            MODULE.FaceSwapRuntime._weight(1.5)

    def test_model_and_restorer_choices_are_strict(self):
        self.assertEqual(MODULE.ghost_model_name(None), "ghost_3_256")
        self.assertEqual(MODULE.FaceSwapRuntime._restorer("none"), "none")
        with self.assertRaises(MODULE.ToolError):
            MODULE.ghost_model_name("ghost_1_256")
        with self.assertRaises(MODULE.ToolError):
            MODULE.FaceSwapRuntime._restorer("gfpgan")

    def test_license_acknowledgement_is_required_before_loading_models(self):
        with self.assertRaises(MODULE.ToolError):
            MODULE.FaceSwapRuntime().run({"license_acknowledged": False})


if __name__ == "__main__":
    unittest.main()

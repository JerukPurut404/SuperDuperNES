"""SDL window and streaming texture through the dummy video driver.
Needs pysdl2, not the extension."""

import os

os.environ.setdefault("SDL_VIDEODRIVER", "dummy")

import pytest

from frontend.convert import FB_BYTES
from frontend.display import Display


def test_display_opens_and_presents_a_frame():
    display = Display(scale=2)
    try:
        display.present(bytes(FB_BYTES))
    finally:
        display.close()


def test_present_rejects_a_short_framebuffer():
    display = Display(scale=1)
    try:
        with pytest.raises(ValueError):
            display.present(bytes(FB_BYTES - 2))
    finally:
        display.close()


def test_zero_scale_is_rejected_before_sdl_starts():
    with pytest.raises(ValueError):
        Display(scale=0)


def test_close_is_idempotent():
    display = Display(scale=1)
    display.close()
    display.close()

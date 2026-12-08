#!/usr/bin/env bash
# Install the KiCad 10 test tooling used by the integration spikes (Ubuntu 24.04 only).
# NOT part of the base dev image on purpose: only needed for tests that talk to a real KiCad.
#
# The first-run wizard that blocks the IPC API is avoided by the hermetic config the tests create
# themselves (python/tests_kicad/conftest.py); this script only installs software.
set -euo pipefail

sudo apt-get update -qq
sudo apt-get install -y -qq software-properties-common xvfb
sudo add-apt-repository -y ppa:kicad/kicad-10.0-releases
sudo apt-get update -qq
sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends kicad kicad-demos

kicad-cli version

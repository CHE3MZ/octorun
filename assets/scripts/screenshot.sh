#!/bin/sh

set -eu

cd assets
termframe octorun > screenshot.svg
resvg screenshot.svg screenshot.png
rm -rf screenshot.svg

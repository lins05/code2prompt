#!/bin/bash

set -x -e

SCRIPTS_DIR=$(dirname "${BASH_SOURCE[0]}")
SCRIPTS_DIR=$(readlink -f $SCRIPTS_DIR)
PROJ_DIR=$(dirname $SCRIPTS_DIR)

cd $PROJ_DIR

cargo build --release

cp -p ~/bin/code2prompt ~/bin/code2prompt.bak
cp ./target/release/code2prompt ~/bin/code2prompt

#!/bin/bash

set -e

export PATH="$HOME/.cargo/bin:$PATH"

echo "Checking for remote changes..."

git fetch

LOCAL=$(git rev-parse @)
REMOTE=$(git rev-parse @{u})

if [ $LOCAL = $REMOTE ]; then
    echo "Already up to date"
    exit 0
fi

echo "Remote changes detected, updating..."

if ! git diff-index --quiet HEAD --; then
    echo "Local changes detected, stashing..."
    git stash push -m "Auto-stash before update $(date)"
    STASHED=true
else
    STASHED=false
fi

echo "Pulling latest changes..."
git pull

if [ "$STASHED" = true ]; then
    echo "Re-applying stashed changes..."
    git stash pop
fi

echo "Building PixelHeart Rust binary..."
cargo build --release -p pixelheart

echo "Restarting service..."
sudo systemctl restart pixelheart

echo "Update complete!"

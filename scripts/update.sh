#!/bin/bash

set -e

export PATH="$HOME/.cargo/bin:$HOME/.local/share/fnm:$PATH"
if command -v fnm >/dev/null 2>&1; then
    eval "$(fnm env)"
fi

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

echo "Installing dependencies..."
npm install

echo "Building native Rust renderer..."
npm run build:renderer

echo "Building client..."
npm run build:client

echo "Restarting service..."
sudo systemctl restart lumiere

echo "Update complete!"

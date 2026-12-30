#!/bin/sh
# What a person does to their charter by hand, for charter-rules.mjs. In the app's container, as its user:
#   sh charter-rules.sh change     another name for the team, Korat on another engine, two members with Thai names, and
#                                  the home folder becomes a git repository (dotfiles)
#   sh charter-rules.sh mistake    a bracket too many in Korat's file
set -eu
cd "$HOME/charter"
case "${1:-}" in
  change)
    git init -q "$HOME"
    sed -i 's/^name: .*/name: แก๊งแมว/' teams/clowder.yaml
    sed -i 's/^engine: .*/engine: omp/' oracles/korat/config.yaml
    printf '  - name: ส้ม\n    role: จับหนู\n  - name: มะลิ\n    role: เฝ้าประตู\n' >> teams/clowder.yaml
    for n in ส้ม มะลิ; do mkdir -p "oracles/$n"; printf 'engine: thclaws\nsoul: เธอคือ%s แมวไทยในทีมนี้ พูดสั้นและตรง\n' "$n" > "oracles/$n/config.yaml"; done ;;
  mistake) sed -i 's/^engine: .*/engine: [omp/' oracles/korat/config.yaml ;;
  *) sed -n 2,6p "$0"; exit 2 ;;
esac

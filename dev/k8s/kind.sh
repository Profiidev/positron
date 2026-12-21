#!/usr/bin/env bash
# Local cluster for the Kubernetes controller. Uses its own kubeconfig, so the
# current kubectl context is never read or changed.
set -euo pipefail

dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
export KUBECONFIG="$dir/kubeconfig"

case "${1:-}" in
up)
  kind create cluster --name positron
  cargo run --manifest-path "$dir/../../backend/Cargo.toml" -- crds --apply
  echo "Start Positron with: KUBECONFIG=$KUBECONFIG K8S_ENABLED=true cargo run -- serve"
  echo "Apply the samples with: kubectl --kubeconfig $KUBECONFIG apply -f $dir/samples.yaml"
  ;;
down)
  kind delete cluster --name positron
  rm -f "$KUBECONFIG"
  ;;
*)
  echo "Usage: $0 up|down" >&2
  exit 1
  ;;
esac

# Keep build-machine paths out of packaged diagnostic messages.
if [[ -z "${CARGO_ENCODED_RUSTFLAGS:-}" && -n "${RUSTFLAGS:-}" ]]; then
  read -r -a wenjian_rust_flags <<< "$RUSTFLAGS"
  printf -v CARGO_ENCODED_RUSTFLAGS '%s\x1f' "${wenjian_rust_flags[@]}"
  CARGO_ENCODED_RUSTFLAGS="${CARGO_ENCODED_RUSTFLAGS%$'\x1f'}"
fi
export CARGO_ENCODED_RUSTFLAGS="${CARGO_ENCODED_RUSTFLAGS:+$CARGO_ENCODED_RUSTFLAGS$'\x1f'}--remap-path-prefix=$PWD=/src/wenjian"

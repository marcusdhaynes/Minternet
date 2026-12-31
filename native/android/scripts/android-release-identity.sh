#!/usr/bin/env bash
# Shared, read-only verification of immutable Android distributions.
# Caller supplies GH_TOKEN, GITHUB_REPOSITORY and ANDROID_HOME. No secrets
# are printed or accepted from the feed.
android_tools="${ANDROID_HOME:?ANDROID_HOME required}/build-tools/35.0.0"
android_expected_package=app.minternet.browser
android_manifest_name=minternet-android-update.json
android_fail(){ printf '::error::%s\n' "$*" >&2; return 1; }
android_verify_apk(){
  local apk="$1" code="$2" sha="$3" size="$4" report actual expected pinned
  [[ "$code" =~ ^[0-9]+$ && "$sha" =~ ^[a-f0-9]{64}$ && "$size" =~ ^[0-9]+$ ]] || android_fail "Invalid Android artifact identity" || return
  [[ "$code" -ge 100000000 && "$code" -le 2100000000 && "$size" -gt 0 && "$size" -lt 52428800 ]] || android_fail "Android artifact bounds invalid" || return
  test -f "$apk" && test "$(stat -c%s "$apk")" = "$size" && test "$(sha256sum "$apk" | cut -d ' ' -f 1)" = "$sha" || android_fail "Android artifact size or checksum mismatch" || return
  "$android_tools/aapt" dump badging "$apk" | grep -F "package: name='$android_expected_package' versionCode='$code'" >/dev/null || android_fail "Android artifact package or version mismatch" || return
  report=$("$android_tools/apksigner" verify --verbose --print-certs "$apk") || return
  actual=$(printf '%s\n' "$report" | sed -n 's/^Signer #1 certificate SHA-256 digest: //p' | tr -d '[:space:]:' | tr '[:upper:]' '[:lower:]')
  expected=$(printf '%s' "${MINTERNET_ANDROID_CERT_SHA256:?Expected signing certificate required}" | tr -d '[:space:]:' | tr '[:upper:]' '[:lower:]')
  pinned=$(sed -n 's/.*String CERT = "\([a-f0-9]*\)";/\1/p' native/android/app/src/main/java/app/minternet/browser/AndroidUpdatePolicy.java)
  [[ "$expected" =~ ^[a-f0-9]{64}$ && "$actual" = "$pinned" && "$actual" = "$expected" ]] || android_fail "Android artifact signer does not match the unchanged updater trust pin" || return
  "$android_tools/zipalign" -c -p 4 "$apk" >/dev/null
}
android_validate_manifest(){
  jq -e --arg package "$android_expected_package" '
    type == "object" and .packageName == $package and
    (.versionCode | type == "number" and . == floor and . >= 100000000 and . <= 2100000000) and
    (.tag == ("android-" + (.versionCode|tostring))) and
    (.size | type == "number" and . == floor and . > 0 and . < 52428800) and
    (.sha256 | type == "string" and test("^[a-f0-9]{64}$"))
  ' "$1" >/dev/null
}
android_read_immutable(){
  local tag="$1" code="$2" sha="$3" size="$4" dest="$5" metadata="$5/release.json"
  mkdir -p "$dest"
  [[ "$tag" = "android-$code" ]] || android_fail "Unexpected immutable Android tag" || return
  gh api "repos/$GITHUB_REPOSITORY/releases/tags/$tag" > "$metadata" || return
  jq -e --arg tag "$tag" --arg sha "sha256:$sha" --argjson size "$size" '
    .tag_name == $tag and .draft == false and .prerelease == false and
    ([.assets[] | select(.name == "Minternet-Android.apk")] | length == 1) and
    ([.assets[] | select(.name == "Minternet-Android.apk") | select(.size == $size and (.digest == null or .digest == $sha))] | length == 1) and
    ([.assets[] | select(.name == "SHA256SUMS.txt")] | length == 1)
  ' "$metadata" >/dev/null || android_fail "Immutable Android release metadata does not match manifest" || return
  gh release download "$tag" --repo "$GITHUB_REPOSITORY" --pattern Minternet-Android.apk --pattern SHA256SUMS.txt --dir "$dest" || return
  awk -v sha="$sha" '$1==sha && $2=="Minternet-Android.apk"{found++} END {exit found!=1}' "$dest/SHA256SUMS.txt" || android_fail "Immutable Android checksum file mismatch" || return
  android_verify_apk "$dest/Minternet-Android.apk" "$code" "$sha" "$size"
}
android_read_predecessor(){
  # An absent release is allowed only for first-ever bootstrap. An existing
  # release with a missing/malformed pointer is NEVER treated as bootstrap.
  local dest="$1" err="$1/api.err"
  mkdir -p "$dest"
  if ! gh api "repos/$GITHUB_REPOSITORY/releases/tags/android-latest" > "$dest/latest.json" 2> "$err"; then
    if grep -Fq '(HTTP 404)' "$err"; then return 2; fi
    cat "$err" >&2; return 1
  fi
  jq -e --arg name "$android_manifest_name" '.tag_name=="android-latest" and .draft==false and .prerelease==false and ([.assets[] | select(.name==$name)] | length==1)' "$dest/latest.json" >/dev/null || android_fail "Stable Android feed missing or ambiguous; preserving all releases" || return
  gh release download android-latest --repo "$GITHUB_REPOSITORY" --pattern "$android_manifest_name" --dir "$dest" || return
  local manifest="$dest/$android_manifest_name"
  android_validate_manifest "$manifest" || android_fail "Stable Android feed invalid; preserving existing release" || return
  local feed_sha feed_size
  feed_sha=$(sha256sum "$manifest" | cut -d ' ' -f 1)
  feed_size=$(stat -c%s "$manifest")
  jq -e --arg name "$android_manifest_name" --arg digest "sha256:$feed_sha" --argjson size "$feed_size" 'any(.assets[]; .name==$name and .size==$size and (.digest==null or .digest==$digest))' "$dest/latest.json" >/dev/null || android_fail "Stable Android manifest metadata mismatch" || return
  android_read_immutable "$(jq -r .tag "$manifest")" "$(jq -r .versionCode "$manifest")" "$(jq -r .sha256 "$manifest")" "$(jq -r .size "$manifest")" "$dest/immutable"
}

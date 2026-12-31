#!/usr/bin/env bash
set -euo pipefail
source native/android/scripts/android-release-identity.sh
apk=release/android/Minternet-Android.apk
new_code="${MINTERNET_ANDROID_VERSION_CODE:?Signed build version required}"
tag="android-$new_code"
manifest="$android_manifest_name"
tmp=$(mktemp -d)
old_id=;stage_id=;old_name=;stage_name=;committed=false;switch_started=false
asset_name(){
  gh api "repos/$GITHUB_REPOSITORY/releases/tags/android-latest" |
    jq -er --arg name "$1" '.assets[]|select(.name==$name)|.id'
}
rename_asset(){
  gh api --method PATCH "repos/$GITHUB_REPOSITORY/releases/assets/$1" -f "name=$2" >/dev/null
}
rollback(){
  local rc=$?
  trap - EXIT
  if [[ "$switch_started" == true && "$committed" != true && -n "$old_id" ]]; then
    # A lost network response does not establish whether PATCH took effect.
    # Inspect the current canonical identity; never overwrite an unrelated
    # concurrently modified feed, and keep immutable prior/candidate APKs.
    local current
    current=$(asset_name "$manifest" 2>/dev/null || true)
    if [[ "$current" == "$stage_id" ]]; then
      rename_asset "$stage_id" "$stage_name" || true
      current=$(asset_name "$manifest" 2>/dev/null || true)
    fi
    if [[ -z "$current" ]]; then
      rename_asset "$old_id" "$manifest" || true
      current=$(asset_name "$manifest" 2>/dev/null || true)
    fi
    if [[ "$current" != "$old_id" ]]; then
      printf '::error::Stable Android pointer rollback could not be confirmed; original asset ID %s and backup name %s retained.\n' "$old_id" "$old_name" >&2
    else
      mkdir -p "$tmp/rollback"
      if gh release download android-latest --repo "$GITHUB_REPOSITORY" --pattern "$manifest" --dir "$tmp/rollback" &&
         cmp "$tmp/current/$manifest" "$tmp/rollback/$manifest"; then
        echo 'Original stable Android feed restored byte-for-byte.' >&2
      else
        echo '::error::Original stable Android feed identity restored; bytes could not be reverified.' >&2
      fi
    fi
  fi
  rm -rf "$tmp"
  exit "$rc"
}
trap rollback EXIT
trap 'exit 143' TERM
trap 'exit 130' INT
new_sha=$(sha256sum "$apk"|cut -d ' ' -f 1)
new_size=$(stat -c%s "$apk")
android_verify_apk "$apk" "$new_code" "$new_sha" "$new_size"
latest=false
if android_read_predecessor "$tmp/current"; then
  latest=true
  prev_code=$(jq -r .versionCode "$tmp/current/$manifest")
  old_id=$(jq -er --arg name "$manifest" '.assets[]|select(.name==$name)|.id' "$tmp/current/latest.json")
  [[ "$old_id" =~ ^[0-9]+$ ]] || android_fail "Invalid stable asset ID"
  if [[ "$prev_code" -gt "$new_code" ]]; then
    echo "Keeping newer verified Android version $prev_code." >> "$GITHUB_STEP_SUMMARY"; exit 0
  fi
  if [[ "$prev_code" -eq "$new_code" ]]; then
    cmp "$apk" "$tmp/current/immutable/Minternet-Android.apk" || android_fail "Conflicting equal-version Android APK; existing feed retained"
    echo "Verified byte-identical Android version $new_code; existing feed unchanged." >> "$GITHUB_STEP_SUMMARY"; exit 0
  fi
else
  rc=$?; [[ "$rc" == 2 ]] || exit "$rc"
fi
(cd release/android && sha256sum Minternet-Android.apk > SHA256SUMS.txt)
# Create immutable source/version distribution before publishing any pointer.
if ! gh api "repos/$GITHUB_REPOSITORY/releases/tags/$tag" > "$tmp/version.json" 2> "$tmp/api.err"; then
  grep -Fq '(HTTP 404)' "$tmp/api.err" || { cat "$tmp/api.err" >&2; exit 1; }
  gh release create "$tag" "$apk" release/android/SHA256SUMS.txt --repo "$GITHUB_REPOSITORY" \
    --target "$GITHUB_SHA" --title "Minternet Android $new_code" --latest=false \
    --notes "Signed Android distribution for $GITHUB_SHA."
fi
android_read_immutable "$tag" "$new_code" "$new_sha" "$new_size" "$tmp/new"
jq -e --arg source "$GITHUB_SHA" '.target_commitish==$source' "$tmp/new/release.json" >/dev/null || android_fail "Immutable Android release source differed"
cmp "$apk" "$tmp/new/Minternet-Android.apk"
jq -nc --arg packageName "$android_expected_package" --arg tag "$tag" --argjson versionCode "$new_code" --argjson size "$new_size" --arg sha256 "$new_sha" \
  '{packageName:$packageName,tag:$tag,versionCode:$versionCode,size:$size,sha256:$sha256}' > "release/android/$manifest"
android_validate_manifest "release/android/$manifest"
notes="$tmp/release-notes.txt"
{
  echo 'Minternet for Android — verified signed distribution.'
  echo "Direct immutable download: https://github.com/$GITHUB_REPOSITORY/releases/download/$tag/Minternet-Android.apk"
  echo "Version code: $new_code; source: $GITHUB_SHA"
  echo 'The stable release contains the verified updater manifest. Its APK is stored at the immutable version tag.'
} > "$notes"
if [[ "$latest" == false ]]; then
  gh release create android-latest "release/android/$manifest" --repo "$GITHUB_REPOSITORY" \
    --title "Minternet for Android — latest verified APK" --notes-file "$notes" --latest=false
else
  suffix="$new_code-${GITHUB_RUN_ID:?Run ID required}-${GITHUB_RUN_ATTEMPT:-1}"
  stage_name="minternet-android-update.next-$suffix.json"
  old_name="minternet-android-update.previous-$prev_code-$suffix.json"
  cp "release/android/$manifest" "$tmp/$stage_name"
  gh release upload android-latest "$tmp/$stage_name" --repo "$GITHUB_REPOSITORY"
  mkdir -p "$tmp/stage"
  gh release download android-latest --repo "$GITHUB_REPOSITORY" --pattern "$stage_name" --dir "$tmp/stage"
  cmp "release/android/$manifest" "$tmp/stage/$stage_name"
  stage_id=$(asset_name "$stage_name")
  [[ "$stage_id" =~ ^[0-9]+$ && "$(asset_name "$manifest")" == "$old_id" ]] || android_fail "Stable Android feed changed during qualification; staging retained"
  mkdir -p "$tmp/recheck"
  gh release download android-latest --repo "$GITHUB_REPOSITORY" --pattern "$manifest" --dir "$tmp/recheck"
  cmp "$tmp/current/$manifest" "$tmp/recheck/$manifest"
  # Preserve the exact old pointer as a named asset until the new pointer is
  # independently downloaded and verified. No --clobber or asset deletion.
  switch_started=true
  rename_asset "$old_id" "$old_name"
  rename_asset "$stage_id" "$manifest"
  [[ "$(asset_name "$manifest")" == "$stage_id" ]]
fi
mkdir -p "$tmp/final"
gh release download android-latest --repo "$GITHUB_REPOSITORY" --pattern "$manifest" --dir "$tmp/final"
cmp "release/android/$manifest" "$tmp/final/$manifest"
committed=true
# Release notes are informational; they cannot affect the verified pointer.
if [[ "$latest" == true ]]; then
  gh release edit android-latest --repo "$GITHUB_REPOSITORY" --title "Minternet for Android — latest verified APK" --notes-file "$notes" --latest=false ||
    echo '::warning::Verified Android updater pointer published; could not refresh optional release notes.'
fi
echo "Published verified immutable Android $tag and stable manifest, signer unchanged." >> "$GITHUB_STEP_SUMMARY"

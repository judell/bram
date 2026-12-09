gh api --paginate repos/judell/bram/releases \
  --jq '.[] as $release
    | $release.assets[]
    | select(
        (.name | contains("macos-arm64")) or
        (.name | contains("macos-intel")) or
        (.name | contains("linux-amd64")) or
        (.name | contains("windows-amd64"))
      )
    | [
        (now | strftime("%Y-%m-%d")),
        $release.tag_name,
        .name,
        ([.download_count - 2, 0] | max)
      ]
    | @csv'


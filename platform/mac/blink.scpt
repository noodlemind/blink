on run argv
  if (count of argv) is 0 then
    error "blink: note text is required"
  end if
  set oldDelims to AppleScript's text item delimiters
  try
    set AppleScript's text item delimiters to " "
    set noteText to argv as text
    set AppleScript's text item delimiters to oldDelims
  on error errMsg
    set AppleScript's text item delimiters to oldDelims
    error errMsg
  end try
  if noteText is "" then
    error "blink: note text is required"
  end if
  do shell script "PATH=\"/opt/homebrew/bin:/usr/local/bin:$HOME/.local/bin:$PATH\"; export PATH; note=" & quoted form of noteText & "; case \"$note\" in *[![:space:]]*) blink -- ++ \"$note\" ;; *) echo 'blink: note text cannot be empty' >&2; exit 1 ;; esac"
end run

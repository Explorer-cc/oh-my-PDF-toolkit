use framework "AppKit"

-- Launch Services lookup does not send Apple events or start either application.
on run
    set workspace to current application's NSWorkspace's sharedWorkspace()
    set flags to 0
    if (workspace's URLForApplicationWithBundleIdentifier:"com.microsoft.Word") is not missing value then set flags to 1
    if (workspace's URLForApplicationWithBundleIdentifier:"com.microsoft.Powerpoint") is not missing value then set flags to flags + 2
    return flags
end run

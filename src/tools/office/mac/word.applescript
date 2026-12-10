on nameInUse(privateName)
    tell application id "com.microsoft.Word" to return exists document privateName
end nameInUse

on exportPrivate(privateFile, privateName, targetPath)
    tell application id "com.microsoft.Word"
        open privateFile read only true add to recent files false
        my checkPrivate(full name of document privateName, privateFile)
        save as document privateName file name targetPath file format format PDF add to recent files false
    end tell
end exportPrivate

on closePrivate(privateFile, privateName)
    tell application id "com.microsoft.Word"
        if exists document privateName then
            my checkPrivate(full name of document privateName, privateFile)
            close document privateName saving no
        end if
    end tell
end closePrivate

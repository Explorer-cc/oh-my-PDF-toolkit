on nameInUse(privateName)
    tell application id "com.microsoft.Powerpoint" to return exists presentation privateName
end nameInUse

on exportPrivate(privateFile, privateName, targetPath)
    set targetFile to POSIX file targetPath
    tell application id "com.microsoft.Powerpoint"
        open privateFile
        -- PowerPoint can acknowledge the open event before registering the presentation.
        repeat 40 times
            if exists presentation privateName then exit repeat
            delay 0.25
        end repeat
        my checkPrivate(full name of presentation privateName, privateFile)
        save presentation privateName in targetFile as save as PDF
    end tell
end exportPrivate

on closePrivate(privateFile, privateName)
    tell application id "com.microsoft.Powerpoint"
        if exists presentation privateName then
            my checkPrivate(full name of presentation privateName, privateFile)
            close presentation privateName saving no
        end if
    end tell
end closePrivate

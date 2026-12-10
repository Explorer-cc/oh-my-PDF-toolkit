on run argv
    set privateFile to (POSIX file (item 1 of argv)) as alias
    set privateName to name of (info for privateFile)
    set targetPath to item 2 of argv
    with timeout of 90 seconds
        if my nameInUse(privateName) then error "同名文档已打开，已停止转换。"
        try
            my exportPrivate(privateFile, privateName, targetPath)
        on error reason number code
            -- A timed-out open may still have opened the private copy. Never close by index.
            if code is not -1743 and code is not -1744 then
                try
                    with timeout of 10 seconds
                        my closePrivate(privateFile, privateName)
                    end timeout
                end try
            end if
            error reason number code
        end try
        my closePrivate(privateFile, privateName)
    end timeout
    return ""
end run

-- Office versions return either POSIX or HFS paths. Aliases resolve symlinks such as /var.
on checkPrivate(reportedPath, privateFile)
    if reportedPath starts with "/" then
        set reportedFile to (POSIX file reportedPath) as alias
    else
        set reportedFile to reportedPath as alias
    end if
    if reportedFile is not privateFile then error "文档路径不符，已停止操作。"
end checkPrivate


$ErrorActionPreference = 'Stop'
$service = New-Object -ComObject 'Schedule.Service'
$service.Connect()
$folder = $service.GetFolder('\')
$sid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$taskName = 'AppOptimizacion-FreeRam-v3-' + $sid

function Test-TaskUserMatches([string] $taskUserId, [string] $expectedSid) {
    if ([string]::IsNullOrWhiteSpace($taskUserId)) { return $false }
    if ($taskUserId -eq $expectedSid) { return $true }
    try {
        $resolved = ([System.Security.Principal.NTAccount]$taskUserId).Translate([System.Security.Principal.SecurityIdentifier]).Value
        return $resolved -eq $expectedSid
    } catch { return $false }
}

function Test-AdministratorTokenGroups([string[]] $csvRows) {
    # WindowsIdentity.Groups excludes deny-only groups. In a normal UAC session,
    # Administrators is deny-only even though the account can request elevation.
    # whoami reports all token groups; match the SID rather than localized names.
    $groups = @($csvRows | ConvertFrom-Csv -Header Name, Type, Sid, Attributes)
    return [bool]@($groups | Where-Object { $_.Sid -eq 'S-1-5-32-544' }).Count
}

function Assert-AdministratorAccount {
    $whoamiPath = [IO.Path]::Combine([Environment]::SystemDirectory, 'whoami.exe')
    $groups = @(& $whoamiPath /groups /fo csv /nh)
    if ($LASTEXITCODE -ne 0) { throw 'No se pudo comprobar el tipo de cuenta de Windows. Inténtalo de nuevo.' }
    if (-not (Test-AdministratorTokenGroups $groups)) {
        throw 'La autorización automática requiere que tu propia cuenta sea administradora.'
    }
}

function Assert-TrustedExecutable([string] $exe) {
    if ($exe -notmatch '^[A-Za-z]:\\') { throw 'El permiso automático requiere una instalación en una unidad local.' }
    $exe = [IO.Path]::GetFullPath($exe)
    # The machine installer records the actual selected location in HKLM.
    # The registry marker and filesystem ACLs must both be valid.
    try {
        $installDir = (Get-ItemProperty -LiteralPath 'HKLM:\Software\Rudy\AppOptimizacion' -Name InstallDir -ErrorAction Stop).InstallDir
    } catch { throw 'Usa el instalador de la app antes de conceder el permiso automático.' }
    if ([string]::IsNullOrWhiteSpace($installDir) -or $installDir -notmatch '^[A-Za-z]:\\') { throw 'La ubicación registrada no es válida.' }
    $installedExe = [IO.Path]::GetFullPath([IO.Path]::Combine($installDir, 'appoptimizacion.exe'))
    if (-not $exe.Equals($installedExe, [StringComparison]::OrdinalIgnoreCase)) {
        throw 'Esta copia no coincide con la app instalada. Abre la app desde su acceso directo.'
    }
    $trusted = @('S-1-5-18', 'S-1-5-32-544', 'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464')
    $item = Get-Item -LiteralPath $exe
    $depth = 0   # 0 = el .exe | 1 = carpeta de instalación | 2+ = carpetas superiores
    while ($null -ne $item) {
        if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw 'La instalación contiene un enlace o junction.' }
        $acl = Get-Acl -LiteralPath $item.FullName
        $owner = $acl.GetOwner([System.Security.Principal.SecurityIdentifier]).Value
        if ($owner -notin $trusted) { throw 'Para liberar memoria automáticamente, elige una carpeta protegida, como Archivos de programa.' }
        # Existing ancestor directories must not be replaceable by an unprivileged user.
        # Include generic-all/write ACEs as well as individual filesystem rights.
        # The install directory (depth 1) also rejects create-file / create-subdirectory
        # (0x2 / 0x4): the elevated process loads DLLs from its own folder first.
        # Higher ancestors keep the narrower mask because drive roots normally grant
        # Authenticated Users the right to create folders.
        $mask = switch ($depth) {
            0       { 0x500D0156 }
            1       { 0x500D0046 }
            default { 0x500D0040 }
        }
        foreach ($rule in $acl.GetAccessRules($true, $true, [System.Security.Principal.SecurityIdentifier])) {
            if ($rule.AccessControlType -eq 'Allow' -and $rule.IdentityReference.Value -notin $trusted -and
                ($rule.PropagationFlags -band [Security.AccessControl.PropagationFlags]::InheritOnly) -eq 0 -and
                (([int]$rule.FileSystemRights -band $mask) -ne 0)) {
                throw ('Permisos de escritura inseguros en ' + $item.FullName)
            }
        }
        $depth++
        $item = if ($item -is [IO.FileInfo]) { $item.Directory } else { $item.Parent }
    }
}

switch ($operation) {
    'validate' {
        Assert-TrustedExecutable $exePath
        Assert-AdministratorAccount
        'OK'
    }
    'remove-all' {
        foreach ($task in $folder.GetTasks(0)) {
            if ($task.Name.StartsWith('AppOptimizacion-FreeRam-v3-') -and $task.Definition.Actions.Count -eq 1 -and
                $task.Definition.Actions.Item(1).Path -eq $exePath) { $folder.DeleteTask($task.Name, 0) }
        }
        # Remove autostart entries for loaded user profiles, only if they point to this executable.
        foreach ($profile in Get-ChildItem Registry::HKEY_USERS) {
            if ($profile.PSChildName -match '^S-1-5-21-[0-9-]+$') {
                $runPath = $profile.PSPath + '\Software\Microsoft\Windows\CurrentVersion\Run'
                if (Test-Path -LiteralPath $runPath) {
                    $value = (Get-ItemProperty -LiteralPath $runPath -Name AppOptimizacionV3 -ErrorAction SilentlyContinue).AppOptimizacionV3
                    if ($value -eq ('"' + $exePath + '" --background')) { Remove-ItemProperty -LiteralPath $runPath -Name AppOptimizacionV3 }
                }
            }
        }
        'OK'
    }
    'install' {
        Assert-TrustedExecutable $exePath
        $identity = [System.Security.Principal.WindowsIdentity]::GetCurrent()
        $principal = New-Object System.Security.Principal.WindowsPrincipal($identity)
        if (-not $principal.IsInRole([System.Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'Se requiere una cuenta administradora.' }
        $definition = $service.NewTask(0)
        $definition.RegistrationInfo.Description = 'AppOptimizacion v3: operación puntual de memoria. Sin disparadores.'
        $definition.Principal.UserId = $sid
        $definition.Principal.LogonType = 3 # interactive token; no password stored
        $definition.Principal.RunLevel = 1
        $definition.Settings.Enabled = $true
        $definition.Settings.AllowDemandStart = $true
        $definition.Settings.StartWhenAvailable = $false
        $definition.Settings.DisallowStartIfOnBatteries = $false
        $definition.Settings.StopIfGoingOnBatteries = $false
        $definition.Settings.MultipleInstances = 2 # ignore a new instance
        $definition.Settings.ExecutionTimeLimit = 'PT2M'
        $action = $definition.Actions.Create(0)
        $action.Path = $exePath
        $action.Arguments = '--free-ram'
        $action.WorkingDirectory = [IO.Path]::GetDirectoryName($exePath)
        # The user's filtered token may read/run, never edit the task.
        $sddl = 'O:BAG:BAD:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGX;;;' + $sid + ')'
        $null = $folder.RegisterTaskDefinition($taskName, $definition, 6, $sid, $null, 3, $sddl)
        'OK'
    }
    'remove' {
        $folder.DeleteTask($taskName, 0)
        'OK'
    }
    'status' {
        try {
            $task = $folder.GetTask($taskName)
            $definition = $task.Definition
            $action = $definition.Actions.Item(1)
            $valid = $task.Enabled -and $action.Path -eq $exePath -and $action.Arguments -eq '--free-ram' -and
                $definition.Actions.Count -eq 1 -and $definition.Triggers.Count -eq 0 -and
                (Test-TaskUserMatches $definition.Principal.UserId $sid) -and $definition.Principal.RunLevel -eq 1
            if ($valid) { 'ready' } else { 'invalid' }
        } catch { 'missing' }
    }
    'run' {
        Assert-TrustedExecutable $exePath
        $task = $folder.GetTask($taskName)
        $definition = $task.Definition
        if ($definition.Actions.Count -ne 1 -or $definition.Actions.Item(1).Path -ne $exePath -or
            $definition.Actions.Item(1).Arguments -ne '--free-ram' -or
            -not (Test-TaskUserMatches $definition.Principal.UserId $sid) -or
            $definition.Principal.RunLevel -ne 1 -or $definition.Triggers.Count -ne 0) { throw 'La tarea no coincide con esta instalación.' }
        if ($task.GetInstances(0).Count -gt 0) { throw 'Ya hay una liberación en curso.' }
        $run = $task.Run($null)
        $instanceId = $run.InstanceGuid
        $deadline = [DateTime]::UtcNow.AddSeconds(120)
        do {
            Start-Sleep -Milliseconds 200
            if ([DateTime]::UtcNow -gt $deadline) { throw 'La operación excedió el tiempo de espera.' }
            $instances = @($task.GetInstances(0) | Where-Object { $_.InstanceGuid -eq $instanceId })
        } while ($instances.Count -gt 0)
        $result = $folder.GetTask($taskName).LastTaskResult
        if ($result -ne 0) { throw ('El helper terminó con código ' + $result + '. Consulta el registro de Windows si persiste.') }
        'OK'
    }
    default { throw 'Operación no válida.' }
}

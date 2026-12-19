$ErrorActionPreference = 'Stop'
$helperPath = Join-Path (Split-Path $PSScriptRoot) 'src-tauri\scripts\helper.ps1'
$parseErrors = $null
$parseTokens = $null
$ast = [Management.Automation.Language.Parser]::ParseFile($helperPath, [ref]$parseTokens, [ref]$parseErrors)
if ($parseErrors.Count -gt 0) { throw 'El helper contiene errores de sintaxis.' }
$functionAst = $ast.Find({ param($node) $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq 'Assert-TrustedExecutable' }, $true)
if ($null -eq $functionAst) { throw 'No se encontró la validación de permisos.' }
# Load only our validation function. Do not register, run or remove any task.
Invoke-Expression $functionAst.Extent.Text
$accountFunction = $ast.Find({ param($node) $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq 'Test-AdministratorTokenGroups' }, $true)
if ($null -eq $accountFunction) { throw 'No se encontró la validación del tipo de cuenta.' }
Invoke-Expression $accountFunction.Extent.Text
$accountCases = @(
    @{ Name='Administradora con UAC sin elevar'; Rows=@('"BUILTIN\Administradores","Alias","S-1-5-32-544","Grupo usado solo para denegar"'); Expected=$true },
    @{ Name='Administradora elevada'; Rows=@('"BUILTIN\Administrators","Alias","S-1-5-32-544","Enabled group, Group owner"'); Expected=$true },
    @{ Name='Cuenta estándar'; Rows=@('"BUILTIN\Usuarios","Alias","S-1-5-32-545","Grupo habilitado"'); Expected=$false },
    @{ Name='Nombre de grupo no sustituye al SID'; Rows=@('"Administradores","Alias","S-1-5-32-545","Enabled group"'); Expected=$false },
    @{ Name='SID debe coincidir exactamente'; Rows=@('"Otra cuenta","Alias","S-1-5-32-5440","Enabled group"'); Expected=$false },
    @{ Name='Lista de grupos vacía'; Rows=@(); Expected=$false }
)
foreach ($case in $accountCases) {
    if ((Test-AdministratorTokenGroups $case.Rows) -ne $case.Expected) { throw ('Falló el caso: ' + $case.Name) }
    Write-Output ('OK: ' + $case.Name)
}
$script:FixtureItem = [pscustomobject]@{ FullName='D:\Program Files\AppOptimizacion\appoptimizacion.exe'; Attributes=[IO.FileAttributes]::Archive; Parent=$null }
function Get-Item { param([string]$LiteralPath) return $script:FixtureItem }
function Get-Acl {
    param([string]$LiteralPath)
    if ($script:FixtureItem.Parent -and $LiteralPath -eq $script:FixtureItem.Parent.FullName) { return $script:FixtureParentAcl }
    return $script:FixtureAcl
}
function Get-ItemProperty { param([string]$LiteralPath, [string]$Name, [string]$ErrorAction) return @{ InstallDir = $script:RegisteredDirectory } }
$script:RegisteredDirectory = [IO.Path]::GetDirectoryName($script:FixtureItem.FullName)
$cases = @(
    @{ Name='Lectura y ejecución'; Sddl='O:BAG:BAD:(A;;0x1200a9;;;BU)'; Rejected=$false },
    @{ Name='GenericAll'; Sddl='O:BAG:BAD:(A;;GA;;;BU)'; Rejected=$true },
    @{ Name='GenericWrite'; Sddl='O:BAG:BAD:(A;;GW;;;BU)'; Rejected=$true },
    @{ Name='WriteData'; Sddl='O:BAG:BAD:(A;;0x2;;;BU)'; Rejected=$true },
    @{ Name='WriteDac'; Sddl='O:BAG:BAD:(A;;WD;;;BU)'; Rejected=$true },
    @{ Name='Propietario no privilegiado'; Sddl='O:BUG:BAD:(A;;0x1200a9;;;BU)'; Rejected=$true }
)
foreach ($case in $cases) {
    $script:FixtureAcl = [Security.AccessControl.FileSecurity]::new()
    $script:FixtureAcl.SetSecurityDescriptorSddlForm($case.Sddl)
    $rejected = $false
    try { Assert-TrustedExecutable $script:FixtureItem.FullName } catch { $rejected = $true }
    if ($rejected -ne $case.Rejected) { throw ('Falló el caso: ' + $case.Name) }
    Write-Output ('OK: ' + $case.Name)
}
$script:FixtureItem.Attributes = [IO.FileAttributes]::ReparsePoint
try { Assert-TrustedExecutable $script:FixtureItem.FullName; throw 'REPARSE_NOT_REJECTED' } catch {
    if ($_.Exception.Message -eq 'REPARSE_NOT_REJECTED') { throw }
}
Write-Output 'OK: reparse point rechazado. No se modificaron permisos ni tareas de Windows.'
$script:FixtureItem.Attributes = [IO.FileAttributes]::Archive
$script:FixtureAcl.SetSecurityDescriptorSddlForm('O:BAG:BAD:(A;;0x1200a9;;;BU)')
foreach ($path in @('C:\Program Files\AppOptimizacion\appoptimizacion.exe', 'E:\Aplicaciones\Optimizador\appoptimizacion.exe')) {
    $script:FixtureItem.FullName = $path
    $script:RegisteredDirectory = [IO.Path]::GetDirectoryName($path)
    Assert-TrustedExecutable $path
    Write-Output "OK: ubicación registrada aceptada en $([IO.Path]::GetPathRoot($path))"
}
$script:RegisteredDirectory = 'E:\OtraCarpeta'
try { Assert-TrustedExecutable $script:FixtureItem.FullName; throw 'UNREGISTERED_COPY_ACCEPTED' } catch {
    if ($_.Exception.Message -eq 'UNREGISTERED_COPY_ACCEPTED') { throw }
}
Write-Output 'OK: copia fuera de la carpeta registrada rechazada.'
$script:RegisteredDirectory = [IO.Path]::GetDirectoryName($script:FixtureItem.FullName)
foreach ($invalidPath in @('appoptimizacion.exe', '\\server\share\appoptimizacion.exe')) {
    try { Assert-TrustedExecutable $invalidPath; throw 'NONLOCAL_COPY_ACCEPTED' } catch {
        if ($_.Exception.Message -eq 'NONLOCAL_COPY_ACCEPTED') { throw }
    }
}
Write-Output 'OK: rutas relativas y de red rechazadas para el permiso automático.'
$script:FixtureParentAcl = [Security.AccessControl.DirectorySecurity]::new()
$script:FixtureParentAcl.SetSecurityDescriptorSddlForm('O:BAG:BAD:(A;;GA;;;BU)')
$script:FixtureItem.Parent = [pscustomobject]@{ FullName='E:\Aplicaciones'; Attributes=[IO.FileAttributes]::Directory; Parent=$null }
try { Assert-TrustedExecutable $script:FixtureItem.FullName; throw 'WRITABLE_ANCESTOR_ACCEPTED' } catch {
    if ($_.Exception.Message -eq 'WRITABLE_ANCESTOR_ACCEPTED') { throw }
}
Write-Output 'OK: archivo protegido dentro de un directorio modificable rechazado.'
$script:FixtureParentAcl.SetSecurityDescriptorSddlForm('O:BAG:BAD:(A;;0x2;;;BU)')
try { Assert-TrustedExecutable $script:FixtureItem.FullName; throw 'ADDFILE_IN_INSTALLDIR_ACCEPTED' } catch {
    if ($_.Exception.Message -eq 'ADDFILE_IN_INSTALLDIR_ACCEPTED') { throw }
}
Write-Output 'OK: carpeta de instalación con permiso de crear archivos rechazada.'
$matchFunction = $ast.Find({ param($node) $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq 'Test-TaskUserMatches' }, $true)
if ($null -eq $matchFunction) { throw 'No se encontró la comparación de usuario de la tarea.' }
Invoke-Expression $matchFunction.Extent.Text
$me = [Security.Principal.WindowsIdentity]::GetCurrent()
$mySid = $me.User.Value
if (-not (Test-TaskUserMatches $mySid $mySid)) { throw 'Falló el caso: SID exacto' }
if (-not (Test-TaskUserMatches $me.Name $mySid)) { throw 'Falló el caso: nombre de la cuenta actual' }
if (Test-TaskUserMatches 'NT AUTHORITY\SYSTEM' $mySid) { throw 'Falló el caso: otra cuenta aceptada' }
if (Test-TaskUserMatches '' $mySid) { throw 'Falló el caso: valor vacío' }
if (Test-TaskUserMatches 'CuentaQueNoExiste123' $mySid) { throw 'Falló el caso: cuenta inexistente' }
Write-Output 'OK: comparación de usuario de la tarea (SID y nombre).'

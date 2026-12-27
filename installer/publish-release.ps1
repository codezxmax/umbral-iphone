# Publica la versión recién compilada en la página "latest" de Releases.
#
# GitHub muestra como fecha el momento en que se publicó esa página, y editarla no la cambia. Por eso
# cada versión estrena una: se prepara completa como borrador, y solo entonces reemplaza a la anterior.
# Si algo falla antes de publicar, la anterior queda como estaba: nunca falta una descarga.
#
# Uso: installer/publish-release.ps1 -Repo dueño/repo -Sha <commit> -NotesFile notas.md -Files a.exe, b.zip
#      -DryRun prepara el borrador, comprueba que GitHub lo recibió bien y lo borra, sin publicar nada.
param(
  [Parameter(Mandatory)][string]$Repo,
  [Parameter(Mandatory)][string]$Sha,
  [Parameter(Mandatory)][string]$NotesFile,
  [Parameter(Mandatory)][string[]]$Files,
  [switch]$DryRun
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$tag = 'latest'
$draftTag = 'latest-nueva'
$retiredTag = 'latest-anterior'
$shortSha = $Sha.Substring(0, 7)

# Llama a la API de GitHub; con -Retry insiste, para los pasos que no conviene dejar a medias.
function Invoke-Api([string[]]$Arguments, [string]$Body, [switch]$Retry, [switch]$AllowMissing) {
  $tries = if ($Retry) { 5 } else { 1 }
  foreach ($i in 1..$tries) {
    $out = if ($Body) { $Body | gh api @Arguments --input - 2>&1 } else { gh api @Arguments 2>&1 }
    $text = $out | Out-String
    if ($LASTEXITCODE -eq 0) { return $(if ($text.Trim()) { $text | ConvertFrom-Json }) }
    if ($AllowMissing -and $text -match 'HTTP 404') { return $null }
    if ($i -lt $tries) { Start-Sleep -Seconds (2 * $i) }
  }
  throw "gh api $($Arguments -join ' '): $text"
}

function Set-Release([long]$Id, [hashtable]$Changes, [switch]$Retry) {
  Invoke-Api @('--method', 'PATCH', "repos/$Repo/releases/$Id") ($Changes | ConvertTo-Json) -Retry:$Retry
}

function Remove-Release([long]$Id) { Invoke-Api @('--method', 'DELETE', "repos/$Repo/releases/$Id") -Retry | Out-Null }

$all = @(Invoke-Api @("repos/$Repo/releases?per_page=100") -Retry)
$old = $all | Where-Object { $_.tag_name -eq $tag -and !$_.draft } | Select-Object -First 1
# Restos de una publicación que se cortó a medias
$all | Where-Object { $_.tag_name -in $draftTag, $retiredTag } | ForEach-Object {
  if ($old -or $_.draft) { Remove-Release $_.id } else { $old = $_ }
}

# 1. La nueva, completa y sin que nadie la vea todavía
$draft = Invoke-Api @('--method', 'POST', "repos/$Repo/releases") (@{
    tag_name         = $draftTag
    target_commitish = $Sha
    name             = "Umbral iPhone — Latest ($shortSha)"
    body             = (Get-Content -Raw $NotesFile).Replace('SHORT_SHA', $shortSha)
    draft            = $true
  } | ConvertTo-Json)
gh release upload $draftTag @Files --repo $Repo
if ($LASTEXITCODE -ne 0) { throw 'No se pudieron subir los archivos' }
$received = @((Invoke-Api @("repos/$Repo/releases/$($draft.id)") -Retry).assets)
foreach ($item in Get-Item $Files) {
  if (!($received | Where-Object { $_.name -eq $item.Name -and $_.state -eq 'uploaded' -and $_.size -eq $item.Length })) {
    throw "No se subió completo: $($item.Name)"
  }
}
if ($DryRun) {
  Remove-Release $draft.id
  return "Ensayo correcto: GitHub recibió $($received.Count) archivos. No se publicó nada."
}

# 2. El cambio: la anterior cede la etiqueta, pero sigue publicada hasta que la nueva ocupe su lugar
if ($old) { Set-Release $old.id @{ tag_name = $retiredTag; make_latest = 'true' } | Out-Null }
try {
  $ref = @{ sha = $Sha; force = $true } | ConvertTo-Json
  if (!(Invoke-Api @('--method', 'PATCH', "repos/$Repo/git/refs/tags/$tag") $ref -AllowMissing)) {
    Invoke-Api @('--method', 'POST', "repos/$Repo/git/refs") (@{ ref = "refs/tags/$tag"; sha = $Sha } | ConvertTo-Json) | Out-Null
  }
  $new = Set-Release $draft.id @{ tag_name = $tag; draft = $false; make_latest = 'true' } -Retry
} catch {
  if ($old) { Set-Release $old.id @{ tag_name = $tag; make_latest = 'true' } -Retry | Out-Null }
  throw
}

# 3. Ya no hace falta la anterior
if ($old) {
  Remove-Release $old.id
  Invoke-Api @('--method', 'DELETE', "repos/$Repo/git/refs/tags/$retiredTag") -AllowMissing | Out-Null
}
"Publicada: $($new.html_url) ($($new.published_at))"

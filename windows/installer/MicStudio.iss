; Paket pemasang MicStudio (Inno Setup 6, D52).
;
; Pemasang hanya menaruh berkas program di Program Files\MicStudio, lalu
; menyerahkan semua langkah sistem ke `MicStudio.exe --install` (registry,
; COM, folder data, shortcut Start menu), yang sudah diuji di VM. Pelepas
; menjalankan `MicStudio.exe --uninstall` lebih dulu dan berhenti bila gagal,
; agar DLL tidak dihapus selagi masih terdaftar.
;
; Build: scripts\build-installer.ps1 (mengisi AppVersion dan StageDir).
; Belum diuji di PC utama.

#ifndef AppVersion
  #error AppVersion belum diisi (pakai scripts\build-installer.ps1)
#endif
#ifndef StageDir
  #error StageDir belum diisi (pakai scripts\build-installer.ps1)
#endif

[Setup]
; Jangan pernah diganti: Windows mengenali pemasangan lama dari AppId ini.
AppId={{6B0E3C1A-8F5D-4C77-9E2B-3D4A5F607182}
AppName=MicStudio
AppVersion={#AppVersion}
AppVerName=MicStudio {#AppVersion}
AppPublisher=IkanAsinn Apps
; Harus sama dengan FOLDERID_ProgramFiles\MicStudio (paths.rs); folder tidak bisa dipilih.
DefaultDirName={commonpf64}\MicStudio
DisableDirPage=yes
UsePreviousAppDir=no
DisableProgramGroupPage=yes
; Shortcut Start menu dibuat oleh --install (D51), bukan oleh pemasang.
CreateAppDir=yes
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
; Aplikasi yang terbuka ditutup sendiri oleh skrip di bawah.
CloseApplications=no
RestartApplications=no
OutputBaseFilename=MicStudioSetup-{#AppVersion}
OutputDir={#StageDir}\..\installer
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
SetupLogging=yes
UninstallDisplayName=MicStudio
UninstallDisplayIcon={app}\MicStudioUi.exe
VersionInfoVersion={#AppVersion}
VersionInfoProductName=MicStudio
VersionInfoDescription=MicStudio Setup
VersionInfoCompany=IkanAsinn Apps
; Tanda tangan kode (D53): build-installer.ps1 -CertThumbprint mengisi /DSign dan
; perintah signtool "mssign"; setup dan pelepas ditandatangani. Tanpa itu paket
; tidak ditandatangani ("Publisher: Unknown").
#ifdef Sign
SignTool=mssign
SignedUninstaller=yes
#endif

[Messages]
ReadyLabel2a=Setup will install MicStudio and add it to your microphone (the Windows default microphone on a first install; an update stays on the same mic). Audio in all apps will drop for a few seconds while the Windows audio service restarts.%n%nEffects start turned off; turn them on from the MicStudio window.
ReadyLabel2b=Setup will install MicStudio and add it to your microphone (the Windows default microphone on a first install; an update stays on the same mic). Audio in all apps will drop for a few seconds while the Windows audio service restarts.%n%nEffects start turned off; turn them on from the MicStudio window.
ConfirmUninstall=Remove MicStudio? Audio in all apps will drop for a few seconds while the Windows audio service restarts. Your backups in ProgramData\MicStudio\backups are kept.

[Files]
Source: "{#StageDir}\MicStudio.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\MicStudioUi.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\MicStudioApo.dll"; DestDir: "{app}"; Flags: ignoreversion
; Bobot profil Kualitas (D58), dibaca APO dari samping DLL. Integritas: hash
; SHA-256 dikompilasi ke DLL (yang ditandatangani), bukan tanda tangan berkas.
Source: "{#StageDir}\MicStudioDfn.msdfn"; DestDir: "{app}"; Flags: ignoreversion
; Lisensi komponen pihak ketiga (scripts\gen-notices.ps1).
Source: "{#StageDir}\THIRD-PARTY-NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Run]
Filename: "{app}\MicStudioUi.exe"; Description: "Open MicStudio"; Flags: postinstall nowait skipifsilent runasoriginaluser

[UninstallDelete]
; DLL lama yang diganti nama saat pembaruan (lihat RenameOldDll).
Type: files; Name: "{app}\MicStudioApo.dll.old*"

[Code]
const
  DllName = 'MicStudioApo.dll';
  // CLSID APO rilis (windows/apo/src/clsid.rs). Tanpa kunci ini audiodg tidak bisa memuat DLL.
  ApoClsidKey = 'SOFTWARE\Classes\CLSID\{c064b6b4-c9ee-4cd9-8158-1fe81d17868a}';

var
  // DLL lama yang diganti nama di ssInstall (kosong bila tidak ada).
  RenamedDll: String;

// Tutup jendela/tray MicStudio di semua sesi dan sisa `MicStudio.exe --autostart`,
// agar berkasnya bisa diganti atau dihapus.
procedure CloseMicStudio;
var
  Code: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM MicStudioUi.exe', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM MicStudio.exe', '', SW_HIDE, ewWaitUntilTerminated, Code);
end;

// Jalankan MicStudio.exe dengan argumen, keluarannya ke berkas log lalu ke log Setup.
// Mengembalikan kode keluar (-1 bila tidak bisa dijalankan) dan beberapa baris terakhir.
function RunMicStudio(const Exe, Args, LogFile: String; var Tail: String): Integer;
var
  Code, I, First: Integer;
  Lines: TArrayOfString;
begin
  Tail := '';
  DeleteFile(LogFile);
  if not Exec(ExpandConstant('{cmd}'), '/C ""' + Exe + '" ' + Args + ' > "' + LogFile + '" 2>&1"',
              '', SW_HIDE, ewWaitUntilTerminated, Code) then
  begin
    Result := -1;
    Tail := SysErrorMessage(Code);
    Exit;
  end;
  Result := Code;
  if LoadStringsFromFile(LogFile, Lines) then
  begin
    First := GetArrayLength(Lines) - 8;
    if First < 0 then First := 0;
    for I := 0 to GetArrayLength(Lines) - 1 do
    begin
      Log('MicStudio: ' + Lines[I]);
      if I >= First then Tail := Tail + Lines[I] + #13#10;
    end;
  end;
end;

// Pembaruan: DLL lama mungkin masih dimuat audiodg, jadi tidak bisa ditimpa.
// Berkas yang sedang dimuat masih bisa diganti nama; DLL baru lalu disalin ke
// nama asli dan audiodg memuatnya setelah layanan audio direstart.
function RenameOldDll: Boolean;
var
  Dll, Old: String;
begin
  Result := True;
  Dll := ExpandConstant('{app}\') + DllName;
  if not FileExists(Dll) then Exit;
  Old := Dll + '.old-' + GetDateTimeString('yyyymmddhhnnss', #0, #0);
  Result := RenameFile(Dll, Old);
  if Result then
  begin
    RenamedDll := Old;
    Log('DLL lama diganti nama: ' + Old);
  end
  else Log('DLL lama tidak bisa diganti nama: ' + Dll);
end;

// Setup dibatalkan atau gagal sesudah DLL lama diganti nama: rollback Inno
// menghapus DLL baru (dianggap berkas baru), padahal registrasi COM masih
// menunjuk ke nama asli. Kembalikan DLL lama ke nama asli.
procedure DeinitializeSetup;
var
  Dll: String;
begin
  if RenamedDll = '' then Exit;
  Dll := AddBackslash(ExpandConstant('{app}')) + DllName;
  if FileExists(Dll) or not FileExists(RenamedDll) then Exit;
  if RenameFile(RenamedDll, Dll) then Log('DLL lama dikembalikan: ' + Dll)
  else
  begin
    // APO masih terdaftar ke nama asli yang kini tidak ada: pengguna harus tahu.
    Log('DLL lama tidak bisa dikembalikan: ' + RenamedDll);
    SuppressibleMsgBox('Setup was cancelled, but the old MicStudio audio component could not be put back.' + #13#10#13#10 +
      'Rename this file:' + #13#10 + RenamedDll + #13#10 + 'back to:' + #13#10 + Dll + #13#10#13#10 +
      'or run Setup again.', mbCriticalError, MB_OK, IDOK);
  end;
end;

procedure DeleteOldDlls;
var
  F: TFindRec;
  Dir: String;
begin
  Dir := ExpandConstant('{app}\');
  if FindFirst(Dir + DllName + '.old*', F) then
  try
    repeat
      if DeleteFile(Dir + F.Name) then Log('Dihapus: ' + F.Name)
      else Log('Belum bisa dihapus (dihapus saat pelepasan): ' + F.Name);
    until not FindNext(F);
  finally
    FindClose(F);
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Code: Integer;
  Tail: String;
begin
  if CurStep = ssInstall then
  begin
    CloseMicStudio;
    if not RenameOldDll then
    begin
      SuppressibleMsgBox('The old MicStudio audio component is in use and cannot be replaced. ' +
        'Restart Windows, then run Setup again. Nothing was changed.', mbCriticalError, MB_OK, IDOK);
      Abort;
    end;
  end
  else if CurStep = ssPostInstall then
  begin
    Code := RunMicStudio(ExpandConstant('{app}\MicStudio.exe'), '--install --restart-audio',
                         ExpandConstant('{tmp}\micstudio-install.log'), Tail);
    // 3 = terpasang, tetapi layanan audio gagal direstart
    // (EXIT_AUDIO_NOT_RESTARTED di windows/app/src/install.rs).
    if Code = 3 then
      SuppressibleMsgBox('MicStudio was installed, but Windows audio could not be restarted. ' +
        'Restart Windows to finish.', mbInformation, MB_OK, IDOK)
    else if Code <> 0 then
      SuppressibleMsgBox('MicStudio was copied, but could not be added to your microphone ' +
        '(exit code ' + IntToStr(Code) + '):' + #13#10#13#10 + Tail + #13#10 +
        'Plug in your mic and run Setup again (for a first install, make it the Windows ' +
        'default microphone first; an update stays on the mic MicStudio is installed on). ' +
        'Or remove MicStudio from Settings > Apps.', mbError, MB_OK, IDOK)
    else
      DeleteOldDlls;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Code: Integer;
  Tail, Exe: String;
begin
  if CurUninstallStep <> usUninstall then Exit;
  CloseMicStudio;
  Exe := ExpandConstant('{app}\MicStudio.exe');
  if not FileExists(Exe) then
  begin
    // Tanpa MicStudio.exe registrasi tidak bisa dilepas; DLL tidak boleh
    // dihapus selama CLSID APO masih ada.
    if RegKeyExists(HKLM64, ApoClsidKey) then
    begin
      Log('MicStudio.exe tidak ada dan CLSID APO masih ada: pelepasan dibatalkan');
      SuppressibleMsgBox('MicStudio.exe is missing, so MicStudio cannot be removed from your ' +
        'microphone. Nothing was deleted. Run Setup again to repair MicStudio, then remove it.',
        mbCriticalError, MB_OK, IDOK);
      Abort;
    end;
    Exit;
  end;
  Code := RunMicStudio(Exe, '--uninstall --restart-audio',
                       ExpandConstant('{tmp}\micstudio-uninstall.log'), Tail);
  if Code = 0 then Exit;
  if RegKeyExists(HKLM64, ApoClsidKey) then
  begin
    // APO masih terdaftar: berkas program dibiarkan, karena menghapus DLL yang
    // masih terdaftar bisa membuat mic bermasalah.
    Log('--uninstall gagal dan CLSID APO masih ada: pelepasan dibatalkan');
    SuppressibleMsgBox('MicStudio could not be removed from your microphone ' +
      '(exit code ' + IntToStr(Code) + '):' + #13#10#13#10 + Tail + #13#10 +
      'Nothing was deleted. Restart Windows and try again.', mbCriticalError, MB_OK, IDOK);
    Abort;
  end;
  // Registrasi sudah hilang (mis. hanya restart audio atau folder data yang
  // bermasalah): berkas program aman dihapus; laporkan sisanya.
  Log('--uninstall melapor galat, tetapi CLSID APO sudah tidak ada: lanjut menghapus berkas');
  SuppressibleMsgBox('MicStudio was removed from your microphone, with a warning ' +
    '(exit code ' + IntToStr(Code) + '):' + #13#10#13#10 + Tail, mbInformation, MB_OK, IDOK);
end;

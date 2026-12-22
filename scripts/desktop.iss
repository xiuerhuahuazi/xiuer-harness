#ifndef BuildVersion
  #error BuildVersion required
#endif
[Setup]
#ifdef TestId
AppId={#TestId}
UsePreviousAppDir=no
#else
AppId=io.github.xiuerhuahuazi.harness
#endif
AppName=xiuer-harness
AppVersion={#BuildVersion}
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\xiuer-harness
DisableProgramGroupPage=yes
UninstallDisplayIcon={app}\xiuer-desktop.exe
OutputDir=..\target\release\bundle\windows
OutputBaseFilename={#OutputName}
CloseApplications=no
RestartApplications=no
#ifdef TestId
Compression=none
#else
Compression=lzma2/fast
SolidCompression=yes
#endif

[Files]
Source: "..\target\release\xiuer-desktop.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Payload}\*"; DestDir: "{app}\runtime"; Flags: ignoreversion recursesubdirs

#ifndef TestId
[Icons]
Name: "{userprograms}\xiuer-harness"; Filename: "{app}\xiuer-desktop.exe"
#endif

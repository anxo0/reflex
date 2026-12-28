; Compile with: ISCC /DVersion=0.1.0 /DOrigen=<folder with ReflexMirror.exe, LICENSE, README.md and THIRD_PARTY.md> /O<output folder> apps\mirror\installer\reflex.iss
; Draw the screens first when the version or the design changes: apps\mirror\installer\construir.ps1 -Version 0.1.0
;
; The wizard is replaced by one frameless Reflex window. Its background and fixed text are images
; drawn from apps\mirror\installer\diseno; buttons, checkboxes, folder, progress and notes are pieces laid on
; top. The standard wizard still runs underneath: its buttons are moved out of sight, so Enter and
; Escape keep working.

#ifndef Version
  #error Pass the version: ISCC /DVersion=x.y.z
#endif
#ifndef Origen
  #error Pass the folder with ReflexMirror.exe, LICENSE, README.md and THIRD_PARTY.md: ISCC /DOrigen=...
#endif
#include "piezas\posiciones.iss"
#if PiezasVersion != Version
  #error The installer screens show another version: run apps\mirror\installer\construir.ps1 -Version {#Version}
#endif

#ifndef IdApp
  #define IdApp "2F3DBCE5-7C68-48AB-BE38-665C6BA22CE7"
#endif

[Setup]
AppId={{{#IdApp}}
AppName=Reflex Mirror
AppVersion={#Version}
AppVerName=Reflex Mirror {#Version}
AppPublisher=Reflex Project
AppPublisherURL=https://github.com/anxo0/reflex
AppSupportURL=https://github.com/anxo0/reflex/issues
AppUpdatesURL=https://github.com/anxo0/reflex/releases
AppCopyright=Copyright (C) anxo0. GPL-3.0-or-later
VersionInfoVersion={#Version}
VersionInfoCompany=Reflex Project
VersionInfoDescription=Reflex Mirror Setup
PrivilegesRequired=admin
DefaultDirName={autopf}\Reflex
DisableDirPage=yes
DisableReadyPage=yes
DisableProgramGroupPage=yes
DisableWelcomePage=no
OutputBaseFilename=ReflexMirror-windows-x64-setup
SetupIconFile=..\..\..\assets\reflex.ico
UninstallDisplayIcon={app}\ReflexMirror.exe
UninstallDisplayName=Reflex Mirror
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern dark
WizardBackColor=#0B0E1A
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
CloseApplications=force
RestartApplications=no
ShowLanguageDialog=auto

[Languages]
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Messages]
spanish.SetupWindowTitle=Instalar Reflex Mirror
spanish.ButtonNext=Instalar
spanish.ButtonFinish=Terminar
spanish.StatusExtractFiles=Copiando archivos
spanish.StatusRunProgram=Terminando la instalación
english.SetupWindowTitle=Install Reflex Mirror
english.ButtonNext=Install
english.ButtonFinish=Finish
english.StatusExtractFiles=Copying files
english.StatusRunProgram=Finishing the installation

[CustomMessages]
spanish.ElegirCarpeta=Elige dónde instalar Reflex Mirror
spanish.Salir=Reflex Mirror no está instalado todavía. ¿Quieres salir?
spanish.Firewall=Abriendo el Firewall para la conexión por Wi-Fi
spanish.Pantalla=Añadiendo Pantalla inalámbrica: puede tardar unos minutos
spanish.Reiniciar=Reinicia el PC para que «Enviar pantalla» funcione.
spanish.PantallaFallo=No se pudo añadir Pantalla inalámbrica: Reflex Mirror te la ofrecerá al usar «Enviar pantalla».
spanish.Abrir=Abrir Reflex Mirror
spanish.Quitando=Quitando archivos
spanish.Previa=Tienes la %1
spanish.QuitandoPrevia=Quitando la versión anterior
english.ElegirCarpeta=Choose where to install Reflex Mirror
english.Salir=Reflex Mirror is not installed yet. Do you want to leave?
english.Firewall=Opening the Firewall for Wi-Fi connections
english.Pantalla=Adding Wireless Display: it can take a few minutes
english.Reiniciar=Restart the PC so screen cast works.
english.PantallaFallo=Wireless Display could not be added: Reflex Mirror will offer it when you use screen cast.
english.Abrir=Open Reflex Mirror
english.Quitando=Removing files
english.Previa=You have %1
english.QuitandoPrevia=Removing the previous version

[Files]
Source: "{#Origen}\ReflexMirror.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Origen}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Origen}\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Origen}\THIRD_PARTY.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "piezas\*.bmp"; Flags: dontcopy

[Icons]
Name: "{autoprograms}\Reflex Mirror"; Filename: "{app}\ReflexMirror.exe"
Name: "{autodesktop}\Reflex Mirror"; Filename: "{app}\ReflexMirror.exe"; Check: QuiereEscritorio

[Run]
; Reflex Mirror updates itself without asking for administrator (shared/update.rs): whoever installs
; it may rewrite this one file. Not the folder: nothing can be added next to the uninstaller.
Filename: "{sys}\icacls.exe"; Parameters: """{app}\ReflexMirror.exe"" /grant ""{%USERDOMAIN}\{username}:(M)"""; Flags: runhidden
; Wi-Fi mirroring and AirPlay listen for the phone: let them in, replacing any earlier rule
; ("Reflex" is the name it had up to 0.1.8).
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""Reflex"""; Flags: runhidden
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""Reflex Mirror"""; Flags: runhidden
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall add rule name=""Reflex Mirror"" dir=in action=allow program=""{app}\ReflexMirror.exe"" profile=private,public"; StatusMsg: "{cm:Firewall}"; Flags: runhidden
Filename: "{app}\ReflexMirror.exe"; Description: "{cm:Abrir}"; Flags: nowait postinstall skipifsilent runasoriginaluser
; After an update from the app, open Reflex again (the silent setup shows no finish page).
Filename: "{app}\ReflexMirror.exe"; Parameters: "--actualizado"; Flags: nowait runasoriginaluser; Check: EsActualizacion

[InstallDelete]
; Rewritten after every install, at the scale and language of this one.
Type: filesandordirs; Name: "{app}\desinstalar"

[UninstallDelete]
; The uninstaller's own screens, copied there at install time.
Type: filesandordirs; Name: "{app}\desinstalar"

[UninstallRun]
; The rule goes; the user's data in %LOCALAPPDATA%\Reflex stays.
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""Reflex"""; Flags: runhidden; RunOnceId: "BorrarFirewall"
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""Reflex Mirror"""; Flags: runhidden; RunOnceId: "BorrarFirewallMirror"

[Code]
const
  // Inno colours are BGR: the brand's dark tokens.
  ColorFondo = $1A0E0B;   // surface #0B0E1A
  ColorCampo = $2E1A15;   // surface-raised #151A2E
  ColorTinta = $FFF2EE;   // ink #EEF2FF
  ColorSuave = $C8ABA3;   // muted #A3ABC8
  ColorHielo = $FFBFA9;   // ice #A9BFFF
  ColorQuieto = $B2938A;  // quiet #8A93B2
  AnchoVentana = 760;
  AltoVentana = 460;
  AltoCabecera = 56;
  InicioPanel = 456;
  WM_NCHITTEST = $84;
  HTCLIENT = 1;
  HTCAPTION = 2;
  GWL_WNDPROC = -4;
  GWL_EXSTYLE = -20;
  WS_EX_APPWINDOW = $40000;
  ClaveDesinstalar = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{{#IdApp}}_is1';

type
  TPieza = record
    Normal, Encima: TBitmapImage;
    X, Y, W, H: Integer;
  end;

var
  Escala, Idioma: String;
  Fondo: TBitmapImage;
  Instalar, Actualizar, Cancelar, CancelarInstalando, Terminar, Cambiar, Cerrar: TPieza;
  OpActualizarSi, OpActualizarNo, OpLimpiaSi, OpLimpiaNo, BorrarSi, BorrarNo: TBitmapImage;
  PreviaTexto: TNewStaticText;
  // The version already installed, '' when there is none; a clean install removes it first.
  Previa: String;
  Limpia, BorrarDatos, Preparando: Boolean;
  EscritorioSi, EscritorioNo, InalambricaSi, InalambricaNo, InalambricaOff, AbrirSi, AbrirNo, Relleno: TBitmapImage;
  RutaTexto, EstadoTexto, CifraTexto, AvisoTexto: TNewStaticText;
  Escritorio, Inalambrica, HayWifi, SaltarPreparando: Boolean;
  Aviso: String;
  ProcAnterior: LongInt;
  Temporizador: LongWord;

function SetWindowLong(Wnd: HWND; Index: Integer; NewLong: LongInt): LongInt;
  external 'SetWindowLongW@user32.dll stdcall';
function CallWindowProc(Proc: LongInt; Wnd: HWND; Msg: UINT; WParam, LParam: LongInt): LongInt;
  external 'CallWindowProcW@user32.dll stdcall';
function SetTimer(Wnd: HWND; Id, Elapse: LongWord; Func: LongWord): LongWord;
  external 'SetTimer@user32.dll stdcall';
function KillTimer(Wnd: HWND; Id: LongWord): Boolean;
  external 'KillTimer@user32.dll stdcall';
function GetCursorPos(var Punto: TPoint): Boolean;
  external 'GetCursorPos@user32.dll stdcall';
function ScreenToClient(Wnd: HWND; var Punto: TPoint): Boolean;
  external 'ScreenToClient@user32.dll stdcall';
function GetSystemMetrics(Index: Integer): Integer;
  external 'GetSystemMetrics@user32.dll stdcall';
function GetDpiForSystem: UINT;
  external 'GetDpiForSystem@user32.dll stdcall';
function GetWindowLong(Wnd: HWND; Index: Integer): LongInt;
  external 'GetWindowLongW@user32.dll stdcall';
function IsWindow(Wnd: HWND): Boolean;
  external 'IsWindow@user32.dll stdcall';
function ShowWindow(Wnd: HWND; Mostrar: Integer): Boolean;
  external 'ShowWindow@user32.dll stdcall';
function DwmSetWindowAttribute(Wnd: HWND; Atributo: Integer; var Valor: Integer; Tamano: Integer): Integer;
  external 'DwmSetWindowAttribute@dwmapi.dll stdcall';

{ Wi-Fi: "Enviar pantalla" needs an adapter whose driver can receive Miracast. }

function DetectarWifi: Boolean;
var
  Archivo, Linea, Valor: String;
  Salida: AnsiString;
  Texto: String;
  Codigo, Fin, Lineas: Integer;
begin
  Result := False;
  Archivo := ExpandConstant('{tmp}\wlan.txt');
  if not Exec(ExpandConstant('{cmd}'), '/c chcp 65001 >nul & "' + ExpandConstant('{sys}') + '\netsh.exe" wlan show drivers > "' + Archivo + '"',
    '', SW_HIDE, ewWaitUntilTerminated, Codigo) then Exit;
  if not LoadStringFromFile(Archivo, Salida) then Exit;
  Texto := LowerCase(String(Salida)) + #10;
  Lineas := 0;
  while Texto <> '' do
  begin
    Fin := Pos(#10, Texto);
    Linea := Trim(Copy(Texto, 1, Fin - 1));
    Delete(Texto, 1, Fin);
    if Pos(':', Linea) > 0 then Lineas := Lineas + 1;
    // "Monitor inalámbrico admitido: Sí (...)", "Wireless Display Supported: Yes (...)"
    if (Pos('monitor inal', Linea) = 1) or (Pos('pantalla inal', Linea) = 1) or (Pos('wireless display', Linea) = 1) then
    begin
      Valor := Trim(Copy(Linea, Pos(':', Linea) + 1, 10));
      Result := (Copy(Valor, 1, 1) = 's') or (Copy(Valor, 1, 1) = 'y');
      Exit;
    end;
  end;
  // A Windows in another language: an adapter lists its driver in many lines; none prints one or two.
  Result := Lineas > 10;
end;

{ Reflex runs the new setup with /VERYSILENT /actualizar=1 (shared/update.rs). }
function EsActualizacion: Boolean;
begin
  Result := ExpandConstant('{param:actualizar|0}') = '1';
end;

function QuiereEscritorio: Boolean;
begin
  Result := Escritorio;
end;

function QuiereInalambrica: Boolean;
begin
  Result := Inalambrica and HayWifi;
end;

{ Up to 0.1.8 the shortcuts were called "Reflex". Ours point to ReflexMirror.exe; only the file
  name is compared, because this 32-bit Setup can read Program Files as Program Files (x86). }
function AccesoAntiguo(const Carpeta: String): Boolean;
var
  Archivo: String;
  Shell: Variant;
begin
  Result := False;
  Archivo := ExpandConstant(Carpeta) + '\Reflex.lnk';
  if not FileExists(Archivo) then Exit;
  try
    Shell := CreateOleObject('WScript.Shell');
    Result := CompareText(ExtractFileName(Shell.CreateShortcut(Archivo).TargetPath), 'ReflexMirror.exe') = 0;
  except
    Log('Could not read ' + Archivo + ': ' + GetExceptionMessage);
  end;
end;

procedure QuitarAccesoAntiguo(const Carpeta: String);
begin
  if AccesoAntiguo(Carpeta) and not DeleteFile(ExpandConstant(Carpeta) + '\Reflex.lnk') then
    Log('Could not delete the old shortcut in ' + ExpandConstant(Carpeta));
end;

{ Pieces }

function Imagen(const Nombre: String; X, Y, W, H: Integer): TBitmapImage;
var
  Archivo: String;
begin
  Archivo := Nombre + '-' + Escala + '.bmp';
  ExtractTemporaryFile(Archivo);
  Result := TBitmapImage.Create(WizardForm);
  Result.Parent := WizardForm;
  Result.Left := ScaleX(X);
  Result.Top := ScaleY(Y);
  Result.Width := ScaleX(W);
  Result.Height := ScaleY(H);
  Result.Stretch := True;
  Result.Bitmap.LoadFromFile(ExpandConstant('{tmp}\') + Archivo);
end;

// Lengua is '-es', '-en', or '' for pieces without text.
function Pieza(const Nombre, Lengua: String; X, Y, W, H: Integer; AlPulsar: TNotifyEvent): TPieza;
begin
  Result.X := X; Result.Y := Y; Result.W := W; Result.H := H;
  Result.Normal := Imagen(Nombre + Lengua, X, Y, W, H);
  Result.Encima := Imagen(Nombre + '-hover' + Lengua, X, Y, W, H);
  Result.Encima.Visible := False;
  Result.Normal.Cursor := crHand;
  Result.Encima.Cursor := crHand;
  Result.Normal.OnClick := AlPulsar;
  Result.Encima.OnClick := AlPulsar;
end;

function Casilla(const Nombre: String; X, Y, W, H: Integer; AlPulsar: TNotifyEvent): TBitmapImage;
begin
  Result := Imagen(Nombre, X, Y, W, H);
  Result.Cursor := crHand;
  Result.OnClick := AlPulsar;
end;

procedure Mostrar(var P: TPieza; Visible: Boolean);
begin
  P.Normal.Visible := Visible;
  P.Encima.Visible := False;
end;

function Texto(X, Y, W, H, Tamano: Integer; Negrita: Boolean; Color, Fondo: TColor): TNewStaticText;
begin
  Result := TNewStaticText.Create(WizardForm);
  Result.Parent := WizardForm;
  Result.AutoSize := False;
  Result.Left := ScaleX(X);
  Result.Width := ScaleX(W);
  Result.Font.Name := 'Segoe UI Variable Text';
  Result.Font.Size := Tamano;
  Result.Font.Color := Color;
  if Negrita then Result.Font.Style := [fsBold];
  Result.Color := Fondo;
  Result.Caption := ' ';
  Result.AdjustHeight;
  // Centred on the line the design left for it.
  Result.Top := ScaleY(Y) + (ScaleY(H) - Result.Height) div 2;
end;

procedure Fondear(const Pantalla: String);
begin
  Fondo.Bitmap.LoadFromFile(ExpandConstant('{tmp}\fondo-') + Pantalla + '-' + Idioma + '-' + Escala + '.bmp');
end;

procedure PintarCasillas;
var
  Bienvenida, Listo: Boolean;
begin
  Bienvenida := WizardForm.CurPageID = wpWelcome;
  Listo := WizardForm.CurPageID = wpFinished;
  // Already installed: the welcome screen asks how instead of where.
  OpActualizarSi.Visible := Bienvenida and (Previa <> '') and not Limpia;
  OpActualizarNo.Visible := Bienvenida and (Previa <> '') and Limpia;
  OpLimpiaSi.Visible := Bienvenida and (Previa <> '') and Limpia;
  OpLimpiaNo.Visible := Bienvenida and (Previa <> '') and not Limpia;
  BorrarSi.Visible := Bienvenida and Limpia and BorrarDatos;
  BorrarNo.Visible := Bienvenida and Limpia and not BorrarDatos;
  if Bienvenida and (Previa <> '') then
  begin
    Mostrar(Actualizar, not Limpia);
    Mostrar(Instalar, Limpia);
  end;
  Bienvenida := Bienvenida and (Previa = '');
  EscritorioSi.Visible := Bienvenida and Escritorio;
  EscritorioNo.Visible := Bienvenida and not Escritorio;
  InalambricaSi.Visible := Bienvenida and HayWifi and Inalambrica;
  InalambricaNo.Visible := Bienvenida and HayWifi and not Inalambrica;
  InalambricaOff.Visible := Bienvenida and not HayWifi;
  // The run list only fills in on the last page.
  AbrirSi.Visible := False;
  AbrirNo.Visible := False;
  if Listo and (WizardForm.RunList.Items.Count > 0) then
  begin
    AbrirSi.Visible := WizardForm.RunList.Checked[0];
    AbrirNo.Visible := not WizardForm.RunList.Checked[0];
  end;
end;

{ Hover: Inno only reports clicks, so a light timer follows the cursor. }

function Dentro(const P: TPieza; X, Y: Integer): Boolean;
begin
  Result := (X >= ScaleX(P.X)) and (X < ScaleX(P.X + P.W)) and (Y >= ScaleY(P.Y)) and (Y < ScaleY(P.Y + P.H));
end;

procedure Seguir(var P: TPieza; X, Y: Integer);
var
  Encima: Boolean;
begin
  if not (P.Normal.Visible or P.Encima.Visible) then Exit;
  Encima := Dentro(P, X, Y);
  if Encima <> P.Encima.Visible then
  begin
    P.Encima.Visible := Encima;
    P.Normal.Visible := not Encima;
  end;
end;

procedure AlTemporizador(Wnd: HWND; Msg: UINT; Id: LongWord; Tiempo: DWORD);
var
  Punto: TPoint;
begin
  if Temporizador = 0 then Exit;
  // Closing Reflex shows a page of its own: the user already chose to install, so carry on.
  // Not while PrepareToInstall still removes the previous version: its waits let this timer run.
  if SaltarPreparando and not Preparando and (WizardForm.CurPageID = wpPreparing) then
  begin
    SaltarPreparando := False;
    WizardForm.NextButton.OnClick(WizardForm.NextButton);
    Exit;
  end;
  if not GetCursorPos(Punto) then Exit;
  ScreenToClient(WizardForm.Handle, Punto);
  Seguir(Instalar, Punto.X, Punto.Y);
  Seguir(Actualizar, Punto.X, Punto.Y);
  Seguir(Cancelar, Punto.X, Punto.Y);
  Seguir(CancelarInstalando, Punto.X, Punto.Y);
  Seguir(Terminar, Punto.X, Punto.Y);
  Seguir(Cambiar, Punto.X, Punto.Y);
  Seguir(Cerrar, Punto.X, Punto.Y);
  // The Firewall step reports itself through the hidden status label.
  if EstadoTexto.Visible and (WizardForm.StatusLabel.Caption <> '') and (EstadoTexto.Caption <> WizardForm.StatusLabel.Caption) then
    EstadoTexto.Caption := WizardForm.StatusLabel.Caption;
end;

{ Dragging: the top band and the blue panel behave as the title bar. }

function ProcVentana(Wnd: HWND; Msg: UINT; WParam, LParam: LongInt): LongInt;
var
  Punto: TPoint;
begin
  Result := CallWindowProc(ProcAnterior, Wnd, Msg, WParam, LParam);
  if (Msg = WM_NCHITTEST) and (Result = HTCLIENT) then
  begin
    Punto.X := LParam and $FFFF;
    Punto.Y := (LParam shr 16) and $FFFF;
    if Punto.X > $7FFF then Punto.X := Punto.X - $10000;
    if Punto.Y > $7FFF then Punto.Y := Punto.Y - $10000;
    ScreenToClient(Wnd, Punto);
    if ((Punto.Y < ScaleY(AltoCabecera)) or (Punto.X >= ScaleX(InicioPanel))) and not Dentro(Cerrar, Punto.X, Punto.Y) then
      Result := HTCAPTION;
  end;
end;

{ Hooks must be released before the window goes away: Windows would still call them. }

procedure SoltarArrastre;
begin
  if ProcAnterior <> 0 then
  begin
    SetWindowLong(WizardForm.Handle, GWL_WNDPROC, ProcAnterior);
    ProcAnterior := 0;
  end;
end;

procedure Soltar;
begin
  if Temporizador <> 0 then
  begin
    KillTimer(0, Temporizador);
    Temporizador := 0;
  end;
  SoltarArrastre;
end;

{ Actions }

procedure Siguiente;
begin
  WizardForm.NextButton.OnClick(WizardForm.NextButton);
end;

procedure PulsarInstalar(Sender: TObject);
begin
  if WizardForm.CurPageID = wpFinished then Soltar;
  Siguiente;
end;

procedure PulsarCancelar(Sender: TObject);
begin
  if WizardForm.CurPageID = wpFinished then PulsarInstalar(Sender)
  else WizardForm.CancelButton.OnClick(WizardForm.CancelButton);
end;

procedure PulsarCambiar(Sender: TObject);
var
  Carpeta: String;
begin
  Carpeta := WizardForm.DirEdit.Text;
  if BrowseForFolder(CustomMessage('ElegirCarpeta'), Carpeta, True) then
  begin
    WizardForm.DirEdit.Text := Carpeta;
    RutaTexto.Caption := MinimizePathName(Carpeta, RutaTexto.Font, RutaTexto.Width);
  end;
end;

procedure PulsarEscritorio(Sender: TObject);
begin
  Escritorio := not Escritorio;
  PintarCasillas;
end;

procedure PulsarInalambrica(Sender: TObject);
begin
  Inalambrica := not Inalambrica;
  PintarCasillas;
end;

procedure PulsarActualizarOp(Sender: TObject);
begin
  Limpia := False;
  PintarCasillas;
end;

procedure PulsarLimpiaOp(Sender: TObject);
begin
  Limpia := True;
  PintarCasillas;
end;

procedure PulsarBorrar(Sender: TObject);
begin
  BorrarDatos := not BorrarDatos;
  PintarCasillas;
end;

procedure PulsarAbrir(Sender: TObject);
begin
  WizardForm.RunList.Checked[0] := not WizardForm.RunList.Checked[0];
  PintarCasillas;
end;

{ Wizard }

procedure EsconderAsistente;
begin
  // Out of sight but alive: they still drive the pages and answer Enter and Escape.
  WizardForm.NextButton.Left := -ScaleX(2000);
  WizardForm.CancelButton.Left := -ScaleX(2000);
  WizardForm.BackButton.Left := -ScaleX(2000);
  WizardForm.OuterNotebook.Visible := False;
  WizardForm.Bevel.Visible := False;
end;

procedure InitializeWizard;
var
  Redondo: Integer;
  Carpeta, Real: String;
begin
  if not RegQueryStringValue(HKA, ClaveDesinstalar, 'DisplayVersion', Previa) then Previa := '';
  // It updates itself without this setup, so the program knows better than the registry.
  if (Previa <> '') and RegQueryStringValue(HKA, ClaveDesinstalar, 'InstallLocation', Carpeta)
    and GetVersionNumbersString(AddBackslash(Carpeta) + 'ReflexMirror.exe', Real) then
  begin
    // 0.1.10.0 is 0.1.10.
    if Copy(Real, Length(Real) - 1, 2) = '.0' then Delete(Real, Length(Real) - 1, 2);
    Previa := Real;
  end;
  Log('Reflex already installed: ' + Previa);
  Limpia := False;
  BorrarDatos := False;
  // An update keeps the desktop shortcut only if it is still there.
  Escritorio := ((Previa = '') and not EsActualizacion) or FileExists(ExpandConstant('{autodesktop}\Reflex Mirror.lnk'))
    or AccesoAntiguo('{autodesktop}');
  Inalambrica := False;
  SaltarPreparando := True;
  HayWifi := DetectarWifi;
  Log('Wi-Fi able to receive screen cast: ' + IntToStr(Ord(HayWifi)));
  if ScaleX(100) >= 175 then Escala := '200'
  else if ScaleX(100) >= 138 then Escala := '150'
  else if ScaleX(100) >= 113 then Escala := '125'
  else Escala := '100';
  if ActiveLanguage = 'spanish' then Idioma := 'es' else Idioma := 'en';
  // A silent install shows no window: nothing to draw.
  if WizardSilent then Exit;

  WizardForm.BorderStyle := bsNone;
  WizardForm.ClientWidth := ScaleX(AnchoVentana);
  WizardForm.ClientHeight := ScaleY(AltoVentana);
  WizardForm.Left := (GetSystemMetrics(0) - WizardForm.Width) div 2;
  WizardForm.Top := (GetSystemMetrics(1) - WizardForm.Height) div 2;
  EsconderAsistente;

  ExtractTemporaryFile('fondo-bienvenida-' + Idioma + '-' + Escala + '.bmp');
  ExtractTemporaryFile('fondo-existente-' + Idioma + '-' + Escala + '.bmp');
  ExtractTemporaryFile('fondo-instalando-' + Idioma + '-' + Escala + '.bmp');
  ExtractTemporaryFile('fondo-listo-' + Idioma + '-' + Escala + '.bmp');
  Fondo := Imagen('fondo-bienvenida-' + Idioma, 0, 0, AnchoVentana, AltoVentana);

  Instalar := Pieza('instalar', '-' + Idioma, {#instalar_X}, {#instalar_Y}, {#instalar_W}, {#instalar_H}, @PulsarInstalar);
  Actualizar := Pieza('actualizar', '-' + Idioma, {#actualizar_X}, {#actualizar_Y}, {#actualizar_W}, {#actualizar_H}, @PulsarInstalar);
  Mostrar(Actualizar, False);
  Cancelar := Pieza('cancelar', '-' + Idioma, {#cancelar_X}, {#cancelar_Y}, {#cancelar_W}, {#cancelar_H}, @PulsarCancelar);
  CancelarInstalando := Pieza('cancelar', '-' + Idioma, {#cancelar_instalando_X}, {#cancelar_instalando_Y}, {#cancelar_instalando_W}, {#cancelar_instalando_H}, @PulsarCancelar);
  Terminar := Pieza('terminar', '-' + Idioma, {#terminar_X}, {#terminar_Y}, {#terminar_W}, {#terminar_H}, @PulsarInstalar);
  Cambiar := Pieza('cambiar', '-' + Idioma, {#cambiar_X}, {#cambiar_Y}, {#cambiar_W}, {#cambiar_H}, @PulsarCambiar);
  Cerrar := Pieza('cerrar', '', {#cerrar_X}, {#cerrar_Y}, {#cerrar_W}, {#cerrar_H}, @PulsarCancelar);

  EscritorioSi := Casilla('escritorio-' + Idioma, {#escritorio_X}, {#escritorio_Y}, {#escritorio_W}, {#escritorio_H}, @PulsarEscritorio);
  EscritorioNo := Casilla('escritorio-no-' + Idioma, {#escritorio_X}, {#escritorio_Y}, {#escritorio_W}, {#escritorio_H}, @PulsarEscritorio);
  InalambricaSi := Casilla('inalambrica-' + Idioma, {#inalambrica_X}, {#inalambrica_Y}, {#inalambrica_W}, {#inalambrica_H}, @PulsarInalambrica);
  InalambricaNo := Casilla('inalambrica-no-' + Idioma, {#inalambrica_X}, {#inalambrica_Y}, {#inalambrica_W}, {#inalambrica_H}, @PulsarInalambrica);
  InalambricaOff := Imagen('inalambrica-off-' + Idioma, {#inalambrica_X}, {#inalambrica_Y}, {#inalambrica_W}, {#inalambrica_H});
  OpActualizarSi := Casilla('op-actualizar-' + Idioma, {#op_actualizar_X}, {#op_actualizar_Y}, {#op_actualizar_W}, {#op_actualizar_H}, @PulsarActualizarOp);
  OpActualizarNo := Casilla('op-actualizar-no-' + Idioma, {#op_actualizar_X}, {#op_actualizar_Y}, {#op_actualizar_W}, {#op_actualizar_H}, @PulsarActualizarOp);
  OpLimpiaSi := Casilla('op-limpia-' + Idioma, {#op_limpia_X}, {#op_limpia_Y}, {#op_limpia_W}, {#op_limpia_H}, @PulsarLimpiaOp);
  OpLimpiaNo := Casilla('op-limpia-no-' + Idioma, {#op_limpia_X}, {#op_limpia_Y}, {#op_limpia_W}, {#op_limpia_H}, @PulsarLimpiaOp);
  BorrarSi := Casilla('borrar-' + Idioma, {#borrar_X}, {#borrar_Y}, {#borrar_W}, {#borrar_H}, @PulsarBorrar);
  BorrarNo := Casilla('borrar-no-' + Idioma, {#borrar_X}, {#borrar_Y}, {#borrar_W}, {#borrar_H}, @PulsarBorrar);
  AbrirSi := Casilla('abrir-' + Idioma, {#abrir_X}, {#abrir_Y}, {#abrir_W}, {#abrir_H}, @PulsarAbrir);
  AbrirNo := Casilla('abrir-no-' + Idioma, {#abrir_X}, {#abrir_Y}, {#abrir_W}, {#abrir_H}, @PulsarAbrir);

  RutaTexto := Texto({#ruta_X}, {#ruta_Y}, {#ruta_W}, {#ruta_H}, 10, False, ColorTinta, ColorCampo);
  RutaTexto.Caption := MinimizePathName(WizardForm.DirEdit.Text, RutaTexto.Font, RutaTexto.Width);
  EstadoTexto := Texto({#estado_X}, {#estado_Y}, {#cifra_X} - {#estado_X} - 8, {#estado_H}, 10, False, ColorSuave, ColorFondo);
  CifraTexto := Texto({#cifra_X}, {#cifra_Y}, {#cifra_W}, {#cifra_H}, 10, True, ColorTinta, ColorFondo);
  CifraTexto.Alignment := taRightJustify;
  Relleno := Imagen('relleno', {#relleno_X}, {#relleno_Y}, {#relleno_W}, {#relleno_H});
  Relleno.Stretch := False;
  PreviaTexto := Texto({#previa_X}, {#previa_Y}, {#cancelar_X} - {#previa_X} - 8, {#previa_H}, 9, False, ColorQuieto, ColorFondo);
  PreviaTexto.Caption := FmtMessage(CustomMessage('Previa'), [Previa]);
  AvisoTexto := Texto({#aviso_X}, {#aviso_Y}, {#aviso_W}, {#aviso_H}, 10, False, ColorHielo, ColorFondo);

  // Windows 11 rounds the corners of the frameless window.
  Redondo := 2;
  DwmSetWindowAttribute(WizardForm.Handle, 33, Redondo, 4);
  ProcAnterior := SetWindowLong(WizardForm.Handle, GWL_WNDPROC, CreateCallback(@ProcVentana));
  Temporizador := SetTimer(0, 0, 40, CreateCallback(@AlTemporizador));
end;

procedure CurPageChanged(CurPageID: Integer);
var
  Bienvenida, Instalando, Listo: Boolean;
begin
  if WizardSilent then Exit;
  Bienvenida := CurPageID = wpWelcome;
  Instalando := (CurPageID = wpInstalling) or (CurPageID = wpPreparing);
  Listo := CurPageID = wpFinished;
  if Bienvenida and (Previa <> '') then Fondear('existente')
  else if Bienvenida then Fondear('bienvenida')
  else if Instalando then Fondear('instalando')
  else if Listo then Fondear('listo');

  Mostrar(Instalar, Bienvenida and (Previa = ''));
  Mostrar(Actualizar, False);
  Mostrar(Cancelar, Bienvenida);
  Mostrar(Cambiar, Bienvenida and (Previa = ''));
  RutaTexto.Visible := Bienvenida and (Previa = '');
  PreviaTexto.Visible := Bienvenida and (Previa <> '');
  Mostrar(CancelarInstalando, Instalando);
  EstadoTexto.Visible := Instalando;
  CifraTexto.Visible := Instalando;
  Relleno.Visible := Instalando;
  Mostrar(Terminar, Listo);
  AvisoTexto.Visible := Listo and (Aviso <> '');
  AvisoTexto.Caption := Aviso;
  PintarCasillas;
  Mostrar(Cerrar, True);
  // The last screen closes the window: stop dragging before that happens.
  if Listo then SoltarArrastre;

  if Instalando and (EstadoTexto.Caption = ' ') then
  begin
    EstadoTexto.Caption := SetupMessage(msgStatusExtractFiles);
    CifraTexto.Caption := '0 %';
    Relleno.Width := 0;
  end;
  EsconderAsistente;
end;

procedure CurInstallProgressChanged(CurProgress, MaxProgress: Integer);
begin
  if (MaxProgress <= 0) or (Relleno = nil) then Exit;
  Relleno.Width := ScaleX({#relleno_W}) * CurProgress div MaxProgress;
  CifraTexto.Caption := IntToStr(CurProgress * 100 div MaxProgress) + ' %';
end;

{ Wireless Display: Windows downloads it, and Reflex reads the marker in %LOCALAPPDATA%\Reflex
  (apps/mirror/miracast.rs) to tell "restart needed" from "missing". Setup runs elevated, so the marker is
  written as the user who launched it, into their own profile. }

procedure AnadirPantalla;
var
  Codigo, Nada: Integer;
begin
  WizardForm.StatusLabel.Caption := CustomMessage('Pantalla');
  if EstadoTexto <> nil then EstadoTexto.Caption := CustomMessage('Pantalla');
  if not Exec(ExpandConstant('{sys}\dism.exe'), '/Online /Add-Capability /CapabilityName:App.WirelessDisplay.Connect~~~~0.0.1.0 /NoRestart',
    '', SW_HIDE, ewWaitUntilTerminated, Codigo) then Codigo := -1;
  Log('DISM Wireless Display: ' + IntToStr(Codigo));
  if (Codigo = 0) or (Codigo = 3010) then
  begin
    ExecAsOriginalUser(ExpandConstant('{cmd}'), '/c (if not exist "%LOCALAPPDATA%\Reflex" mkdir "%LOCALAPPDATA%\Reflex") & echo %DATE% %TIME%> "%LOCALAPPDATA%\Reflex\pantalla_inalambrica_instalada.txt"',
      '', SW_HIDE, ewWaitUntilTerminated, Nada);
    Aviso := CustomMessage('Reiniciar');
  end
  else
    Aviso := CustomMessage('PantallaFallo');
end;

{ The uninstaller cannot reach the pieces inside Setup: keep its screens, at this scale and
  language, next to the program. }

procedure GuardarPieza(const Origen, Destino: String);
var
  Archivo: String;
begin
  Archivo := Origen + '-' + Escala + '.bmp';
  ExtractTemporaryFile(Archivo);
  if not FileCopy(ExpandConstant('{tmp}\') + Archivo, ExpandConstant('{app}\desinstalar\') + Destino + '.bmp', False) then
    Log('Could not keep the uninstaller piece ' + Archivo);
end;

procedure GuardarDesinstalador;
var
  L: String;
begin
  L := '-' + Idioma;
  ForceDirectories(ExpandConstant('{app}\desinstalar'));
  GuardarPieza('fondo-desinstalar' + L, 'fondo-desinstalar');
  GuardarPieza('fondo-desinstalando' + L, 'fondo-desinstalando');
  GuardarPieza('fondo-desinstalado' + L, 'fondo-desinstalado');
  GuardarPieza('cancelar' + L, 'cancelar');
  GuardarPieza('cancelar-hover' + L, 'cancelar-hover');
  GuardarPieza('desinstalar' + L, 'desinstalar');
  GuardarPieza('desinstalar-hover' + L, 'desinstalar-hover');
  GuardarPieza('terminar' + L, 'terminar');
  GuardarPieza('terminar-hover' + L, 'terminar-hover');
  GuardarPieza('cerrar', 'cerrar');
  GuardarPieza('cerrar-hover', 'cerrar-hover');
  GuardarPieza('relleno', 'relleno');
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
  begin
    GuardarDesinstalador;
    // The new shortcuts are already there: the old ones would be duplicates.
    QuitarAccesoAntiguo('{autoprograms}');
    QuitarAccesoAntiguo('{autodesktop}');
    if QuiereInalambrica then AnadirPantalla;
  end;
  // Windows opens the uninstaller through this line: /SILENT drops the stock confirmation and
  // final message, /REFLEX asks for Reflex's own screens instead.
  if CurStep = ssDone then
    RegWriteStringValue(HKA, ClaveDesinstalar, 'UninstallString',
      '"' + ExpandConstant('{uninstallexe}') + '" /SILENT /REFLEX');
end;

{ Clean install: the previous version goes first, with its own uninstaller and no windows. }

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Linea, Programa: String;
  Codigo, Espera: Integer;
begin
  Result := '';
  if not Limpia or (Previa = '') then Exit;
  if EstadoTexto <> nil then EstadoTexto.Caption := CustomMessage('QuitandoPrevia');
  if not RegQueryStringValue(HKA, ClaveDesinstalar, 'UninstallString', Linea) then Exit;
  Linea := Trim(Linea);
  if Copy(Linea, 1, 1) = '"' then
  begin
    Delete(Linea, 1, 1);
    Programa := Copy(Linea, 1, Pos('"', Linea) - 1);
  end
  else
    Programa := Linea;
  Log('Clean install: removing ' + Previa + ' with ' + Programa);
  Preparando := True;
  try
    if FileExists(Programa) then
    begin
      Exec(Programa, '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART', '', SW_HIDE, ewWaitUntilTerminated, Codigo);
      // The uninstaller hands over to a copy of itself and returns at once: it is done when
      // its key and its own file are gone.
      Espera := 0;
      while (RegKeyExists(HKA, ClaveDesinstalar) or FileExists(Programa)) and (Espera < 240) do
      begin
        Sleep(250);
        Espera := Espera + 1;
      end;
      Sleep(500);
      Log('Previous version removed: ' + IntToStr(Ord(not FileExists(Programa))));
    end;
    if BorrarDatos then
      ExecAsOriginalUser(ExpandConstant('{cmd}'), '/c rmdir /s /q "%LOCALAPPDATA%\Reflex"', '', SW_HIDE, ewWaitUntilTerminated, Codigo);
  finally
    Preparando := False;
  end;
end;

procedure CancelButtonClick(CurPageID: Integer; var Cancel, Confirm: Boolean);
begin
  if WizardSilent then Exit;
  // Asked here, so the hooks are released only when leaving for real.
  Confirm := False;
  Cancel := MsgBox(CustomMessage('Salir'), mbConfirmation, MB_YESNO) = IDYES;
  if Cancel then Soltar;
end;

procedure DeinitializeSetup;
begin
  if Temporizador <> 0 then KillTimer(0, Temporizador);
  Temporizador := 0;
end;


{ ---------------------------------------------------------------------------------------------
  Uninstaller: the same frameless window in three screens (confirm, uninstalling, done). Windows
  starts it with /SILENT /REFLEX, so the stock confirmation and final message never show; the
  progress window is restyled. Without /REFLEX a silent uninstall stays silent. }

var
  DPiezas: String;
  DPpp: Integer;
  DModo, DRespuesta: Boolean;
  Lienzo: TSetupForm;
  DFondo, DRelleno: TBitmapImage;
  DCancelar, DDesinstalar, DTerminar, DCerrar: TPieza;
  DEstado, DCifra: TNewStaticText;
  DProcAnterior: LongInt;
  DTemporizador: LongWord;
  DVentana: HWND;
  DProgreso: Boolean;

function E(V: Integer): Integer;
begin
  Result := V * DPpp div 96;
end;

function TieneParametro(const Nombre: String): Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to ParamCount do
    if CompareText(ParamStr(I), Nombre) = 0 then Result := True;
end;

function DImagen(const Nombre: String; X, Y, W, H: Integer): TBitmapImage;
begin
  Result := TBitmapImage.Create(Lienzo);
  Result.Parent := Lienzo;
  Result.Left := E(X);
  Result.Top := E(Y);
  Result.Width := E(W);
  Result.Height := E(H);
  Result.Stretch := True;
  Result.Bitmap.LoadFromFile(DPiezas + Nombre + '.bmp');
end;

function DPieza(const Nombre: String; X, Y, W, H: Integer; AlPulsar: TNotifyEvent): TPieza;
begin
  Result.X := X; Result.Y := Y; Result.W := W; Result.H := H;
  Result.Normal := DImagen(Nombre, X, Y, W, H);
  Result.Encima := DImagen(Nombre + '-hover', X, Y, W, H);
  Result.Encima.Visible := False;
  Result.Normal.Cursor := crHand;
  Result.Encima.Cursor := crHand;
  Result.Normal.OnClick := AlPulsar;
  Result.Encima.OnClick := AlPulsar;
end;

function DTexto(X, Y, W, H: Integer; Negrita: Boolean; Color: TColor): TNewStaticText;
begin
  Result := TNewStaticText.Create(Lienzo);
  Result.Parent := Lienzo;
  Result.AutoSize := False;
  Result.Left := E(X);
  Result.Width := E(W);
  Result.Font.Name := 'Segoe UI Variable Text';
  Result.Font.Size := 10;
  Result.Font.Color := Color;
  if Negrita then Result.Font.Style := [fsBold];
  Result.Color := ColorFondo;
  Result.Caption := ' ';
  Result.AdjustHeight;
  Result.Top := E(Y) + (E(H) - Result.Height) div 2;
end;

function DDentro(const P: TPieza; X, Y: Integer): Boolean;
begin
  Result := (P.Normal <> nil) and (X >= E(P.X)) and (X < E(P.X + P.W)) and (Y >= E(P.Y)) and (Y < E(P.Y + P.H));
end;

procedure DSeguir(var P: TPieza; X, Y: Integer);
var
  Encima: Boolean;
begin
  if P.Normal = nil then Exit;
  if not (P.Normal.Visible or P.Encima.Visible) then Exit;
  Encima := DDentro(P, X, Y);
  if Encima <> P.Encima.Visible then
  begin
    P.Encima.Visible := Encima;
    P.Normal.Visible := not Encima;
  end;
end;

procedure DAlTemporizador(Wnd: HWND; Msg: UINT; Id: LongWord; Tiempo: DWORD);
var
  Punto: TPoint;
  Barra: TNewProgressBar;
begin
  // Inno frees the progress window on its own once files are gone: check before touching it.
  if (DTemporizador = 0) or (Lienzo = nil) or not IsWindow(DVentana) then Exit;
  if GetCursorPos(Punto) then
  begin
    ScreenToClient(DVentana, Punto);
    DSeguir(DCancelar, Punto.X, Punto.Y);
    DSeguir(DDesinstalar, Punto.X, Punto.Y);
    DSeguir(DTerminar, Punto.X, Punto.Y);
    DSeguir(DCerrar, Punto.X, Punto.Y);
  end;
  if DProgreso and (DRelleno <> nil) then
  begin
    Barra := UninstallProgressForm.ProgressBar;
    if Barra.Max > Barra.Min then
    begin
      DRelleno.Width := E({#d_relleno_W}) * (Barra.Position - Barra.Min) div (Barra.Max - Barra.Min);
      DCifra.Caption := IntToStr((Barra.Position - Barra.Min) * 100 div (Barra.Max - Barra.Min)) + ' %';
    end;
  end;
end;

function DProcVentana(Wnd: HWND; Msg: UINT; WParam, LParam: LongInt): LongInt;
var
  Punto: TPoint;
begin
  Result := CallWindowProc(DProcAnterior, Wnd, Msg, WParam, LParam);
  if (Msg = WM_NCHITTEST) and (Result = HTCLIENT) then
  begin
    Punto.X := LParam and $FFFF;
    Punto.Y := (LParam shr 16) and $FFFF;
    if Punto.X > $7FFF then Punto.X := Punto.X - $10000;
    if Punto.Y > $7FFF then Punto.Y := Punto.Y - $10000;
    ScreenToClient(Wnd, Punto);
    if ((Punto.Y < E(AltoCabecera)) or (Punto.X >= E(InicioPanel))) and not (DDentro(DCerrar, Punto.X, Punto.Y) and DCerrar.Normal.Visible) then
      Result := HTCAPTION;
  end;
end;

procedure DSoltar;
begin
  if DTemporizador <> 0 then
  begin
    KillTimer(0, DTemporizador);
    DTemporizador := 0;
  end;
  if (DProcAnterior <> 0) and IsWindow(DVentana) then
    SetWindowLong(DVentana, GWL_WNDPROC, DProcAnterior);
  DProcAnterior := 0;
end;

procedure DOlvidar;
begin
  DCancelar.Normal := nil; DCancelar.Encima := nil;
  DDesinstalar.Normal := nil; DDesinstalar.Encima := nil;
  DTerminar.Normal := nil; DTerminar.Encima := nil;
  DCerrar.Normal := nil; DCerrar.Encima := nil;
  DRelleno := nil;
  DEstado := nil;
  DCifra := nil;
end;

{ Lays the frame on a form: size, centred, rounded, its background, close button and hooks. }
procedure Enmarcar(Forma: TSetupForm; const Pantalla: String; ConCerrar: Boolean; AlCerrar: TNotifyEvent);
var
  Redondo: Integer;
begin
  Lienzo := Forma;
  DOlvidar;
  Forma.BorderStyle := bsNone;
  Forma.Color := ColorFondo;
  Forma.ClientWidth := E(AnchoVentana);
  Forma.ClientHeight := E(AltoVentana);
  Forma.Left := (GetSystemMetrics(0) - Forma.Width) div 2;
  Forma.Top := (GetSystemMetrics(1) - Forma.Height) div 2;
  DFondo := DImagen('fondo-' + Pantalla, 0, 0, AnchoVentana, AltoVentana);
  DCerrar := DPieza('cerrar', {#cerrar_X}, {#cerrar_Y}, {#cerrar_W}, {#cerrar_H}, AlCerrar);
  DCerrar.Normal.Visible := ConCerrar;
  // Without a border Windows would leave the window out of the taskbar.
  DVentana := Forma.Handle;
  SetWindowLong(Forma.Handle, GWL_EXSTYLE, GetWindowLong(Forma.Handle, GWL_EXSTYLE) or WS_EX_APPWINDOW);
  Redondo := 2;
  DwmSetWindowAttribute(Forma.Handle, 33, Redondo, 4);
  DProcAnterior := SetWindowLong(Forma.Handle, GWL_WNDPROC, CreateCallback(@DProcVentana));
  DTemporizador := SetTimer(0, 0, 40, CreateCallback(@DAlTemporizador));
end;

procedure DAceptar(Sender: TObject);
begin
  DRespuesta := True;
  Lienzo.Close;
end;

procedure DRechazar(Sender: TObject);
begin
  DRespuesta := False;
  Lienzo.Close;
end;

{ Hidden buttons keep Enter and Escape working. }
procedure Teclas(Forma: TSetupForm; ConCancelar: Boolean);
var
  Boton: TNewButton;
begin
  Boton := TNewButton.Create(Forma);
  Boton.Parent := Forma;
  Boton.Left := -E(2000);
  Boton.Default := True;
  Boton.ModalResult := mrOk;
  Boton := TNewButton.Create(Forma);
  Boton.Parent := Forma;
  Boton.Left := -E(2000);
  Boton.Cancel := True;
  if ConCancelar then Boton.ModalResult := mrCancel else Boton.ModalResult := mrOk;
end;

function Pantalla(const Nombre: String; Confirmar: Boolean): Boolean;
var
  Forma: TSetupForm;
begin
  Forma := CreateCustomForm(E(AnchoVentana), E(AltoVentana), True, True);
  try
    if Confirmar then
    begin
      Enmarcar(Forma, Nombre, True, @DRechazar);
      DCancelar := DPieza('cancelar', {#cancelar_X}, {#cancelar_Y}, {#cancelar_W}, {#cancelar_H}, @DRechazar);
      DDesinstalar := DPieza('desinstalar', {#desinstalar_X}, {#desinstalar_Y}, {#desinstalar_W}, {#desinstalar_H}, @DAceptar);
    end
    else
    begin
      Enmarcar(Forma, Nombre, True, @DAceptar);
      DTerminar := DPieza('terminar', {#terminar_X}, {#terminar_Y}, {#terminar_W}, {#terminar_H}, @DAceptar);
    end;
    Teclas(Forma, Confirmar);
    DRespuesta := False;
    Result := (Forma.ShowModal = mrOk) or DRespuesta;
    DSoltar;
  finally
    Lienzo := nil;
    DOlvidar;
    Forma.Free;
  end;
end;

function InitializeUninstall: Boolean;
var
  Origen: String;
  Busqueda: TFindRec;
  Codigo: Integer;
begin
  Result := True;
  DPpp := GetDpiForSystem;
  if DPpp < 96 then DPpp := 96;
  Origen := ExpandConstant('{app}\desinstalar\');
  if not FileExists(Origen + 'fondo-desinstalar.bmp') then Exit;
  // Inside a silent uninstall started by hand or by a tool, nothing is shown.
  if UninstallSilent and not TieneParametro('/REFLEX') then Exit;

  // The uninstall removes the folder: read the screens from a copy.
  DPiezas := AddBackslash(GetTempDir) + 'reflex-desinstalar\';
  ForceDirectories(DPiezas);
  if FindFirst(Origen + '*.bmp', Busqueda) then
  try
    repeat
      FileCopy(Origen + Busqueda.Name, DPiezas + Busqueda.Name, False);
    until not FindNext(Busqueda);
  finally
    FindClose(Busqueda);
  end;

  if not TieneParametro('/CONFIRMADO') then
    if not Pantalla('desinstalar', True) then
    begin
      Result := False;
      Exit;
    end;

  if not UninstallSilent then
  begin
    // Opened straight from unins000.exe: the stock confirmation would follow, so start again
    // quietly with the user's answer, once this copy has let go.
    Exec(ExpandConstant('{cmd}'), '/c ping -n 2 127.0.0.1 >nul & start "" "' + ExpandConstant('{uninstallexe}') + '" /SILENT /REFLEX /CONFIRMADO',
      '', SW_HIDE, ewNoWait, Codigo);
    Result := False;
    Exit;
  end;
  DModo := True;
end;

procedure InitializeUninstallProgressForm;
var
  F: TUninstallProgressForm;
begin
  if not DModo then Exit;
  F := UninstallProgressForm;
  F.OuterNotebook.Visible := False;
  F.Bevel.Visible := False;
  F.CancelButton.Left := -E(2000);
  Enmarcar(F, 'desinstalando', False, nil);
  DEstado := DTexto({#d_estado_X}, {#d_estado_Y}, {#d_cifra_X} - {#d_estado_X} - 8, {#d_estado_H}, False, ColorSuave);
  DEstado.Caption := CustomMessage('Quitando');
  DCifra := DTexto({#d_cifra_X}, {#d_cifra_Y}, {#d_cifra_W}, {#d_cifra_H}, True, ColorTinta);
  DCifra.Alignment := taRightJustify;
  DCifra.Caption := '0 %';
  DRelleno := DImagen('relleno', {#d_relleno_X}, {#d_relleno_Y}, {#d_relleno_W}, {#d_relleno_H});
  DRelleno.Stretch := False;
  DRelleno.Width := 0;
  DProgreso := True;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if not DModo then Exit;
  if CurUninstallStep = usPostUninstall then
  begin
    // The progress window may already be freed with its pieces: let go of it by handle only.
    DProgreso := False;
    DSoltar;
    if IsWindow(DVentana) then ShowWindow(DVentana, 0);
    Lienzo := nil;
    DOlvidar;
    Pantalla('desinstalado', False);
  end;
end;

procedure DeinitializeUninstall;
begin
  DSoltar;
  if DPiezas <> '' then DelTree(DPiezas, True, True, True);
end;

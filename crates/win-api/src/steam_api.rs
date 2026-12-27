//! steam_api.dll with no Steam client running. A mod that offers Steam features asks once whether it
//! can have them ([`init`]) and is told no, as on a PC where Steam is closed. Everything else answers 0,
//! which is also "none" and "failed" in this API, and is logged once by name, because a mod should not
//! get that far. The flat API is cdecl.

use std::collections::HashSet;

use x86_jit::{ExecError, HostRet, Machine};

use crate::Entry;

const S: &str = "steam_api.dll";

pub(crate) const FUNCTIONS: &[Entry] = &[
    (S, "SteamInternal_SteamAPI_Init", init),
    (S, "SteamInternal_ContextInit", nothing),
    (S, "SteamInternal_FindOrCreateGameServerInterface", nothing),
    (S, "SteamInternal_FindOrCreateUserInterface", nothing),
    (S, "SteamAPI_GetHSteamPipe", nothing),
    (S, "SteamAPI_GetHSteamUser", nothing),
    (S, "SteamAPI_Shutdown", nothing),
    (S, "SteamAPI_ManualDispatch_Init", nothing),
    (S, "SteamAPI_ManualDispatch_RunFrame", nothing),
    (S, "SteamAPI_ManualDispatch_GetNextCallback", nothing),
    (S, "SteamAPI_ManualDispatch_FreeLastCallback", nothing),
    (S, "SteamAPI_ManualDispatch_GetAPICallResult", nothing),
    (S, "SteamAPI_ISteamApps_GetLaunchCommandLine", nothing),
    (
        S,
        "SteamAPI_ISteamFriends_ActivateGameOverlayInviteDialog",
        nothing,
    ),
    (S, "SteamAPI_ISteamUser_GetSteamID", nothing),
    (S, "SteamAPI_ISteamMatchmaking_GetLobbyByIndex", nothing),
    (S, "SteamAPI_ISteamMatchmaking_GetLobbyData", nothing),
    (
        S,
        "SteamAPI_ISteamMatchmaking_GetLobbyMemberByIndex",
        nothing,
    ),
    (S, "SteamAPI_ISteamMatchmaking_GetLobbyOwner", nothing),
    (S, "SteamAPI_ISteamMatchmaking_GetNumLobbyMembers", nothing),
    (S, "SteamAPI_ISteamMatchmaking_JoinLobby", nothing),
    (S, "SteamAPI_ISteamMatchmaking_LeaveLobby", nothing),
    (S, "SteamAPI_ISteamMatchmaking_RequestLobbyData", nothing),
    (S, "SteamAPI_ISteamMatchmaking_SetLobbyData", nothing),
    (S, "SteamAPI_ISteamMatchmaking_SetLobbyJoinable", nothing),
    (S, "SteamAPI_ISteamMatchmaking_SetLobbyMemberLimit", nothing),
];

/// The names already logged.
#[derive(Default)]
struct Logged(HashSet<String>);

fn log_once(m: &mut Machine, what: &str) {
    let name = m.thunk_name(m.cpu().eip).unwrap_or_else(|| S.to_owned());
    if m.ext::<Logged>().is_none() {
        m.set_ext(Logged::default());
    }
    if m.ext_mut::<Logged>()
        .expect("just installed")
        .0
        .insert(name.clone())
    {
        eprintln!("[win-api] {name}: Steam is not running, {what}");
    }
}

/// `ESteamAPIInitResult SteamInternal_SteamAPI_Init(const char* versions, SteamErrMsg* message)`
fn init(m: &mut Machine) -> Result<HostRet, ExecError> {
    const NO_STEAM_CLIENT: u32 = 2;
    let message = m.arg(1)?;
    if message != 0 {
        // `char[1024]`
        m.mem_mut()
            .write_bytes(message, b"Steam is not running.\0")?;
    }
    log_once(m, "the mod is told so");
    m.set_eax(NO_STEAM_CLIENT);
    Ok(HostRet::Ret)
}

/// Every other function: 0 in EDX:EAX, since some results (Steam ids, call handles) are 64 bits.
fn nothing(m: &mut Machine) -> Result<HostRet, ExecError> {
    log_once(m, "answered 0");
    m.cpu_mut().gpr[2] = 0;
    m.set_eax(0);
    Ok(HostRet::Ret)
}

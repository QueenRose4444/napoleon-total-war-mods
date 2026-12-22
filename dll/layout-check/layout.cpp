// Checks steam_sockets.rs against the real Steamworks headers. Compile only (32-bit):
//   cl /c /Zs /I <sdk>\public layout-check\layout.cpp
#include <stddef.h>
#include "steam/steam_api.h"
#include "steam/isteamnetworkingsockets.h"
#include "steam/isteamnetworkingutils.h"
#define S(x) static_assert(x, #x)
S(sizeof(void*) == 4);
S(sizeof(SteamNetworkingIdentity) == 136);
S(sizeof(SteamNetConnectionInfo_t) == 696);
S(offsetof(SteamNetConnectionInfo_t, m_hListenSocket) == 144);
S(offsetof(SteamNetConnectionInfo_t, m_idPOPRelay) == 172);
S(offsetof(SteamNetConnectionInfo_t, m_eState) == 176);
S(offsetof(SteamNetConnectionInfo_t, m_szEndDebug) == 184);
S(offsetof(SteamNetConnectionInfo_t, m_nFlags) == 440);
S(sizeof(SteamNetConnectionStatusChangedCallback_t) == 712);
S(offsetof(SteamNetConnectionStatusChangedCallback_t, m_info) == 8);
S(offsetof(SteamNetConnectionStatusChangedCallback_t, m_eOldState) == 704);
S(SteamNetConnectionStatusChangedCallback_t::k_iCallback == 1221);
S(offsetof(SteamNetworkingMessage_t, m_nConnUserData) == 152);
S(offsetof(SteamNetworkingMessage_t, m_pfnRelease) == 180);
S(sizeof(SteamNetworkingConfigValue_t) == 16);
S(offsetof(SteamNetworkingConfigValue_t, m_val) == 8);
S(k_ESteamNetworkingIdentityType_SteamID == 16);

package vendor.qti.hardware.radio.uim_remote_client;
@VintfStability
interface IUimRemoteServiceClientResponse {
  oneway void uimRemoteServiceClientApduResp(int slot, int status);
  oneway void uimRemoteServiceClientEventResp(int slot, int status);
}

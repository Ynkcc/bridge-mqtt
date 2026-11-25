package vendor.qti.hardware.radio.uim_remote_client;
import vendor.qti.hardware.radio.uim_remote_client.IUimRemoteServiceClientResponse;
import vendor.qti.hardware.radio.uim_remote_client.IUimRemoteServiceClientIndication;
import vendor.qti.hardware.radio.uim_remote_client.UimRemoteEventReqType;
@VintfStability
interface IUimRemoteServiceClient {
  oneway void uimRemoteServiceClientApduReq(int slot, int status, in byte[] apduResp);
  oneway void uimRemoteServiceClientEventReq(int slot, in UimRemoteEventReqType event);
  void setCallback(IUimRemoteServiceClientResponse response, IUimRemoteServiceClientIndication indication);
}

package vendor.qti.hardware.radio.uim_remote_client;
import vendor.qti.hardware.radio.uim_remote_client.UimRemoteClientCardInitStatusType;
@VintfStability
interface IUimRemoteServiceClientIndication {
  oneway void uimRemoteServiceClientApduInd(in byte[] apduCmd);
  oneway void uimRemoteServiceClientCardInitStatusInd(in UimRemoteClientCardInitStatusType status);
  oneway void uimRemoteServiceClientConnectInd();
  oneway void uimRemoteServiceClientDisconnectInd();
  oneway void uimRemoteServiceClientPowerDownInd(boolean powerDown, int mode);
  oneway void uimRemoteServiceClientPowerUpInd(boolean powerUp, int slot, boolean hasVoltageClass, int voltageClass);
  oneway void uimRemoteServiceClientResetInd();
  oneway void uimRemoteServiceClientServiceInd(boolean available);
  oneway void uimRemoteServiceClientRadioStateIndication(int slot, int state);
}

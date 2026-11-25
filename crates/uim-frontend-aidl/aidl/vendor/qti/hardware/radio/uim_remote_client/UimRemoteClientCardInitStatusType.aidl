package vendor.qti.hardware.radio.uim_remote_client;
import vendor.qti.hardware.radio.uim_remote_client.UimRemoteClientAppInfo;
@VintfStability
parcelable UimRemoteClientCardInitStatusType {
  byte numOfActiveSlots;
  byte numOfApps;
  UimRemoteClientAppInfo[] appInfo;
}

The bundled scrcpy server is from the Windows x64 scrcpy 5.1 release.
Upstream source and protocol: https://github.com/Genymobile/scrcpy/tree/v5.1
Server SHA-256: 7adb82c9634e015df3b34d7eef44a2a0fde4cd2a5d302a886e438e47f15c1739

Apricot embeds the server and the hierarchy/display helpers. OpenH264 is linked
from source by Cargo. The bundled license files cover both upstream components.

To rebuild the hierarchy helper with JDK and D8 8.3.37, run from src-tauri:

    javac --release 8 -d target/android-tools android-tools/ApricotHierarchy.java android-tools/ApricotDisplay.java
    java -cp <path-to-r8.jar> com.android.tools.r8.D8 --min-api 33 --output resources/scrcpy/apricot-ui.jar target/android-tools/ApricotHierarchy.class target/android-tools/ApricotDisplay.class 'target/android-tools/ApricotDisplay$1.class' target/android-tools/DemandTracker.class

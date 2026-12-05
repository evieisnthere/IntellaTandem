"""The Intella Tandem mainboard, rev A: a Raspberry Pi Compute Module 5
carrier that makes the Tandem a real console.

Sources for the circuits (see ../README.md for the full list):
  * CM5: Raspberry Pi CM5 datasheet pinout; M.2, HDMI 5 V, USB 3 power,
    MagJack ESD and SD power copied from Raspberry Pi's CM5 IO Board design.
  * TPS568230 5 V buck: TI datasheet SLVSEY5C, Table 3 (5 V / 600 kHz row).
  * USB2514B hub: Microchip DS00001692C (CFG_SEL=00: individual port power).
  * PCM5102A DAC: TI SLAS859C, Figure 33 (hardware-controlled, 3.3 V).
  * TPS2051C / TPS2069C port switches: TI SLVSAU6.
"""

from model import Design

D = Design(rev="A", date="2026-12-04")

GND = "GND"
D.power_nets = ["GND", "+12V", "+5V", "+3V3_CM", "+3V3_AUX", "+3V3_A", "+3V3_M2", "HDMI_5V", "SD_VDD",
                "VBUS_P1", "VBUS_P2", "VBUS_P3", "VBUS_P4", "VBUS_BAYA", "VBUS_KEY"]
# nets whose source ERC can't see (a connector, a switch output, a ferrite)
D.needs_flag = {"IR_VS", "GND", "+12V", "+5V", "+3V3_A", "+3V3_M2", "HDMI_5V", "SD_VDD", "+3V3_AUX",
                "VBUS_P1", "VBUS_P2", "VBUS_P3", "VBUS_P4", "VBUS_BAYA", "VBUS_KEY", "+3V3_CM"}

# =====================================================================
D.use_sheet("Power", "power.kicad_sch")
# 12 V in: fuse, then a TVS that clamps surges and, if the plug is
# reversed, conducts so the fuse opens.
D.add("J", "Connector:Barrel_Jack_Switch", "12V 5A", {"1": "VIN_RAW", "2": GND}, ref="J1", nc=["3"],
      footprint="Connector_BarrelJack:BarrelJack_CUI_PJ-063AH_Horizontal",
      fields={"MPN": "CUI PJ-063AH"})
D.add("F", "Device:Fuse", "5A", {"1": "VIN_RAW", "2": "+12V"}, ref="F1",
      footprint="Fuse:Fuse_Littelfuse-NANO2-451_453", fields={"MPN": "Littelfuse 0451005.MRL"})
D.add("D", "Device:D_Zener", "SMBJ15A", {"K": "+12V", "A": GND}, ref="D1",
      footprint="Diode_SMD:D_SMB", fields={"MPN": "Littelfuse SMBJ15A"})
D.add("C", "Device:C_Polarized", "100u 25V", {"1": "+12V", "2": GND}, ref="C1",
      footprint="Capacitor_SMD:CP_Elec_8x10", fields={"MPN": "Panasonic EEE-FK1E101P"})

# 5 V / 8 A: TPS568230, Eco-mode, 600 kHz (TI Table 3: 2.2 uH, Rupper 220k, Rlower 30k)
D.add("U", "Regulator_Switching:TPS568230", "TPS568230RJER", {
    "BST": "BUCK5_BST", "VIN": "+12V", "SW": "BUCK5_SW", "GND": GND, "PGOOD": "PG_5V", "NC": GND,
    "SS": "BUCK5_SS", "EN": "BUCK5_EN", "AGND": GND, "FB": "BUCK5_FB", "MODE": "BUCK5_MODE", "VCC": "BUCK5_VCC"},
    ref="U1", fields={"MPN": "TI TPS568230RJER"})
D.C("100n", "BUCK5_BST", "BUCK5_SW", near="U1")
D.decouple("+12V", ["10u", "10u", "100n"], near="U1", size_for=None)
for c in D.parts[-3:-1]:
    c.footprint = "Capacitor_SMD:C_1210_3225Metric"
    c.value = "10u 25V"
D.R("100k", "+12V", "BUCK5_EN", near="U1")          # EN divider: on above ~7 V
D.R("20k", "BUCK5_EN", GND, near="U1")
D.C("22n", "BUCK5_SS", GND, near="U1")              # ~2.6 ms soft start
D.C("1u", "BUCK5_VCC", GND, near="U1")
D.R("330k", "BUCK5_VCC", "BUCK5_MODE", near="U1")   # Eco-mode, 600 kHz
D.R("5.1k", "BUCK5_MODE", GND, near="U1")
D.R("220k", "+5V", "BUCK5_FB", near="U1")
D.R("30k", "BUCK5_FB", GND, near="U1")
D.C("100p", "+5V", "BUCK5_FB", near="U1")
D.R("100k", "+5V", "PG_5V", near="U1")
D.add("L", "Device:L", "2.2u", {"1": "BUCK5_SW", "2": "+5V"}, ref="L1",
      footprint="Inductor_SMD:L_Coilcraft_XAL7070-XXX", fields={"MPN": "Coilcraft XAL7070-222MEC"})
for _ in range(4):
    D.C("22u 10V", "+5V", GND, size="1206", near="L1")
D.C("100n", "+5V", GND, near="L1")

# 3.3 V for the support chips: on only while the CM5 is (EN = CM5's own 3.3 V),
# so nothing back-powers the module's USB or GPIO when it's off.
D.add("U", "Regulator_Linear:TLV75533PDBV", "TLV75533PDBV", {
    "IN": "+5V", "GND": GND, "EN": "+3V3_CM", "OUT": "+3V3_AUX"}, ref="U2", nc=["NC"],
    fields={"MPN": "TI TLV75533PDBVR"})
D.C("1u", "+5V", GND, near="U2")
D.C("1u", "+3V3_AUX", GND, near="U2")
D.C("10u", "+3V3_AUX", GND, size="0805", near="U2")
D.add("TP", "Connector:TestPoint", "5V", {"1": "+5V"}, footprint="TestPoint:TestPoint_Pad_D1.5mm")
D.add("TP", "Connector:TestPoint", "12V", {"1": "+12V"}, footprint="TestPoint:TestPoint_Pad_D1.5mm")
D.add("TP", "Connector:TestPoint", "GND", {"1": GND}, footprint="TestPoint:TestPoint_Pad_D1.5mm")
D.add("TP", "Connector:TestPoint", "PG", {"1": "PG_5V"}, footprint="TestPoint:TestPoint_Pad_D1.5mm")

# =====================================================================
D.use_sheet("Compute Module 5", "cm5.kicad_sch", "A2")
cm5 = {
    # power
    "+5v_(Input)": "+5V", "+3.3v_(Output)": "+3V3_CM", "GPIO_VREF(1.8v/3.3v_Input)": "+3V3_CM",
    "GND": GND, "VBAT": "VBAT",
    # Ethernet
    "Ethernet_Pair0_P": "ETH0_P", "Ethernet_Pair0_N": "ETH0_N", "Ethernet_Pair1_P": "ETH1_P", "Ethernet_Pair1_N": "ETH1_N",
    "Ethernet_Pair2_P": "ETH2_P", "Ethernet_Pair2_N": "ETH2_N", "Ethernet_Pair3_P": "ETH3_P", "Ethernet_Pair3_N": "ETH3_N",
    "Ethernet_nLED3(3.3v)": "ETH_nLED3", "Ethernet_nLED2(3.3v)": "ETH_nLED2",
    # fan
    "FAN_PWM": "FAN_PWM", "FAN_TACHO": "FAN_TACHO",
    # front panel and system
    "LED_nACT": "LED_nACT", "LED_nPWR": "LED_nPWR", "PWR_BUT": "PWR_BUT", "nRPIBOOT": "SERVICE_n",
    "USB_OTG_ID": "USB_OTG_ID",
    # GPIO (see README: GPIO map)
    "GPIO2": "I2C1_SDA", "GPIO3": "I2C1_SCL",
    "GPIO5": "LED_P1", "GPIO6": "LED_P2", "GPIO12": "LED_P3", "GPIO13": "LED_P4",
    "GPIO8": "DISP_CS", "GPIO10": "DISP_MOSI", "GPIO11": "DISP_SCLK", "GPIO22": "DISP_DC", "GPIO27": "DISP_RES",
    "GPIO14": "UART_TX", "GPIO15": "UART_RX",
    "GPIO18": "I2S_BCK", "GPIO19": "I2S_LRCK", "GPIO21": "I2S_DOUT", "GPIO25": "DAC_XSMT",
    "GPIO23": "IR_IN", "GPIO24": "EJECT_n",
    # microSD (CM5 Lite)
    "SD_CLK": "SD_CLK", "SD_CMD": "SD_CMD", "SD_DAT0": "SD_DAT0", "SD_DAT1": "SD_DAT1", "SD_DAT2": "SD_DAT2",
    "SD_DAT3": "SD_DAT3", "SD_PWR_ON": "SD_PWR_ON",
    # USB 2 (hub, or the service port)
    "USB2_P": "USB2_P", "USB2_N": "USB2_N",
    # PCIe to M.2 (Bay B)
    "PCIe_nCLKREQ": "PCIE_nCLKREQ", "PCIE_nWAKE": "PCIE_nWAKE", "PCIE_PWR_EN": "PCIE_PWR_EN", "PCIe_nRST": "PCIE_nRST",
    "PCIe_CLK_P": "PCIE_CLK_P", "PCIe_CLK_N": "PCIE_CLK_N", "PCIe_RX_P": "PCIE_RX_P", "PCIe_RX_N": "PCIE_RX_N",
    "PCIe_TX_P": "PCIE_TX_P", "PCIe_TX_N": "PCIE_TX_N", "VBUS_EN": "VBUS_EN",
    # USB 3 port 0: Bay A (the disc drive), port 1: the Intella Key slot
    "USB3-0-RX_P": "BAYA_SSRX_P", "USB3-0-RX_N": "BAYA_SSRX_N", "USB3-0-TX_P": "BAYA_SSTX_P", "USB3-0-TX_N": "BAYA_SSTX_N",
    "USB3-0-D_P": "BAYA_D_P", "USB3-0-D_N": "BAYA_D_N",
    "USB3-1-RX_P": "KEY_SSRX_P", "USB3-1-RX_N": "KEY_SSRX_N", "USB3-1-TX_P": "KEY_SSTX_P", "USB3-1-TX_N": "KEY_SSTX_N",
    "USB3-1-D_P": "KEY_D_P", "USB3-1-D_N": "KEY_D_N",
    # HDMI0
    "HDMI0_TX2_P": "HDMI_D2_P", "HDMI0_TX2_N": "HDMI_D2_N", "HDMI0_TX1_P": "HDMI_D1_P", "HDMI0_TX1_N": "HDMI_D1_N",
    "HDMI0_TX0_P": "HDMI_D0_P", "HDMI0_TX0_N": "HDMI_D0_N", "HDMI0_CLK_P": "HDMI_CK_P", "HDMI0_CLK_N": "HDMI_CK_N",
    "HDMI0_SDA": "HDMI_SDA", "HDMI0_SCL": "HDMI_SCL", "HDMI0_CEC": "HDMI_CEC", "HDMI0_HOTPLUG": "HDMI_HPD",
}
CM5_NC = ["Ethernet_SYNC_OUT(3.3v)", "EEPROM_nWP", "ID_SC", "ID_SD", "GPIO4", "GPIO7", "GPIO9", "GPIO16", "GPIO17",
          "GPIO20", "GPIO26", "SD_DAT4", "SD_DAT5", "SD_DAT6", "SD_DAT7", "SD_VDD_Override", "SCL0", "SDA0",
          "+1.8v_(Output)", "WiFi_nDisable", "BT_nDisable", "CC1", "CC2", "CAM_GPIO0", "CAM_GPIO1", "PMIC_ENABLE"]
CM5_NC += [f"MIPI{m}_{s}_{pn}" for m in (0, 1) for s in ("D0", "D1", "D2", "D3", "C") for pn in ("P", "N")]
CM5_NC += [f"HDMI1_{s}" for s in ("TX2_P", "TX2_N", "TX1_P", "TX1_N", "TX0_P", "TX0_N", "CLK_P", "CLK_N",
                                  "SDA", "SCL", "CEC", "HOTPLUG")]
D.add("M", "Tandem:ComputeModule5-CM5", "Raspberry Pi CM5", cm5, ref="M1", nc=CM5_NC,
      fields={"MPN": "Raspberry Pi CM5 (any; CM5 Lite uses the microSD slot)",
              "Mating": "2x Hirose DF40C-100DS-0.4V(51)"})
for _ in range(4):
    D.C("10u", "+5V", GND, size="0805", near="M1")
for _ in range(4):
    D.C("100n", "+5V", GND, near="M1")
D.C("10u", "+3V3_CM", GND, size="0805", near="M1")
D.add("BT", "Device:Battery_Cell", "CR2032", {"+": "VBAT", "-": GND}, ref="BT1",
      footprint="Battery:BatteryHolder_Keystone_3034_1x20mm", fields={"MPN": "Keystone 3034"})
# fan (Raspberry Pi 5 active-cooler pinout: 5V, PWM, GND, TACH)
D.add("J", "Connector_Generic:Conn_01x04", "FAN", {"1": "+5V", "2": "FAN_PWM", "3": GND, "4": "FAN_TACHO"},
      ref="J2", footprint="Connector_JST:JST_SH_BM04B-SRSS-TB_1x04-1MP_P1.00mm_Vertical",
      fields={"MPN": "JST BM04B-SRSS-TB"})
D.R("10k", "+3V3_CM", "FAN_PWM", near="J2")

# =====================================================================
D.use_sheet("USB", "usb.kicad_sch", "A2")
# USB 2: normally to the hub; the SERVICE switch reroutes it to the rear
# USB-C port and holds nRPIBOOT low, for flashing with rpiboot.
D.add("U", "Interface_USB:FSUSB42MUX", "FSUSB42MUX", {
    "VCC": "+3V3_AUX", "SEL": "SERVICE_n", "D+": "USB2_P", "D-": "USB2_N", "GND": GND,
    "HSD1-": "SVC_D_N", "HSD1+": "SVC_D_P", "HSD2-": "HUB_UP_N", "HSD2+": "HUB_UP_P", "~{OE}": GND},
    ref="U3", fields={"MPN": "onsemi FSUSB42MUX"})
D.C("100n", "+3V3_AUX", GND, near="U3")
D.R("10k", "+3V3_CM", "SERVICE_n", near="U3")
D.add("SW", "Switch:SW_SPDT", "SERVICE", {"1": "SERVICE_n", "2": GND, "3": "USB_OTG_ID"}, ref="SW3",
      footprint="Button_Switch_THT:SW_Slide_SPDT_Angled_CK_OS102011MA1Q", fields={"MPN": "C&K OS102011MA1QN1"})
D.add("J", "Connector:USB_C_Receptacle_USB2.0_16P", "SERVICE", {
    "GND": GND, "CC1": "SVC_CC1", "CC2": "SVC_CC2", "D+": "SVC_D_P", "D-": "SVC_D_N", "SHIELD": GND},
    ref="J3", nc=["VBUS", "SBU1", "SBU2"],
    footprint="Connector_USB:USB_C_Receptacle_GCT_USB4105-xx-A_16P_TopMnt_Horizontal",
    fields={"MPN": "GCT USB4105-GF-A"})
D.R("5.1k", "SVC_CC1", GND, near="J3")
D.R("5.1k", "SVC_CC2", GND, near="J3")

# USB2514B: four controller ports (default strap config: self-powered,
# individual port power and over-current sense)
hub = {"VDDA33": "+3V3_AUX", "VDD33": "+3V3_AUX", "VSS": GND, "TEST": GND,
       "USBDM_UP": "HUB_UP_N", "USBDP_UP": "HUB_UP_P", "XTALOUT": "HUB_XO", "XTALIN/CLKIN": "HUB_XI",
       "PLLFILT": "HUB_PLLFILT", "CRFILT": "HUB_CRFILT", "RBIAS": "HUB_RBIAS", "RESET_N": "HUB_RESET_n",
       "VBUS_DET": "+3V3_AUX", "SDA/SMBDATA/NON_REM1": "HUB_NONREM1", "SCL/SMBCLK/CFG_SEL0": "HUB_CFG0",
       "HS_IND/CFG_SEL1": "HUB_CFG1", "SUSP_IND/LOCAL_PWR/NON_REM0": "HUB_SUSP"}
for n in range(1, 5):
    hub[f"USBDM_DN{n}/PRT_DIS_M{n}"] = f"P{n}_D_N"
    hub[f"USBDP_DN{n}/PRT_DIS_P{n}"] = f"P{n}_D_P"
    hub[f"PRTPWR{n}/BC_EN{n}"] = f"P{n}_PWR_EN"
    hub[f"OCS_N{n}"] = f"P{n}_OC_n"
D.add("U", "Interface_USB:USB2514B_Bi", "USB2514B", hub, ref="U4", fields={"MPN": "Microchip USB2514B-AEZC"})
for _ in range(6):
    D.C("100n", "+3V3_AUX", GND, near="U4")
D.C("4.7u", "+3V3_AUX", GND, size="0805", near="U4")
D.C("100n", "HUB_PLLFILT", GND, near="U4")
D.C("100n", "HUB_CRFILT", GND, near="U4")
D.R("12k 1%", "HUB_RBIAS", GND, near="U4")
D.R("10k", "+3V3_AUX", "HUB_RESET_n", near="U4")
D.C("1u", "HUB_RESET_n", GND, near="U4")
for n in ("HUB_NONREM1", "HUB_CFG0", "HUB_CFG1", "HUB_SUSP"):
    D.R("10k", n, GND, near="U4")
D.add("Y", "Device:Crystal_GND24", "24MHz", {"1": "HUB_XI", "3": "HUB_XO", "2": GND, "4": GND}, ref="Y1",
      footprint="Crystal:Crystal_SMD_3225-4Pin_3.2x2.5mm", fields={"MPN": "Abracon ABM8-24.000MHZ-10-1-U-T (CL 10 pF)"},
      near="U4")
D.C("15p", "HUB_XI", GND, near="Y1")
D.C("15p", "HUB_XO", GND, near="Y1")

for n in range(1, 5):
    D.add("U", "Power_Management:TPS2051CDBV", "TPS2051C", {
        "IN": "+5V", "GND": GND, "EN": f"P{n}_PWR_EN", "~{FLT}": f"P{n}_OC_n", "OUT": f"VBUS_P{n}"},
        fields={"MPN": "TI TPS2051CDBVR (0.5 A)"}, near=f"J{3 + n}")
    D.C("100n", "+5V", GND, near=f"J{3 + n}")
    D.R("10k", "+3V3_AUX", f"P{n}_OC_n", near=f"J{3 + n}")
    D.C("47u 10V", f"VBUS_P{n}", GND, size="1206", near=f"J{3 + n}")
    D.add("U", "Power_Protection:USBLC6-2SC6", "USBLC6-2SC6", {
        "I/O1": f"P{n}_D_P", "I/O2": f"P{n}_D_N", "GND": GND, "VBUS": f"VBUS_P{n}"},
        fields={"MPN": "ST USBLC6-2SC6"}, near=f"J{3 + n}")
    D.add("J", "Connector:USB_A", f"PLAYER {n}", {
        "VBUS": f"VBUS_P{n}", "D-": f"P{n}_D_N", "D+": f"P{n}_D_P", "GND": GND, "Shield": GND},
        ref=f"J{3 + n}", footprint="Connector_USB:USB_A_Molex_67643_Horizontal",
        fields={"MPN": "Molex 0676432910"})

# USB 3: Bay A (internal, the slot drive's own USB 3 lead) and the front
# Intella Key slot. Power switches as on the CM5 IO Board (AP22653, ILIM 15k).
for name, j in (("BAYA", "J8"), ("KEY", "J9")):
    D.add("U", "Tandem:AP2553W6", "AP22653W6", {
        "IN": "+5V", "GND": GND, "EN": "VBUS_EN", "nFault": f"{name}_OC_n", "ILIM": f"{name}_ILIM",
        "OUT": f"VBUS_{name}"}, fields={"MPN": "Diodes AP22653W6-7"}, near=j)
    D.R("15k 1%", f"{name}_ILIM", GND, near=j)
    D.R("100k", "+3V3_CM", f"{name}_OC_n", near=j)
    D.C("100n", "+5V", GND, near=j)
    D.C("100u 6.3V", f"VBUS_{name}", GND, size="1206", near=j)
    D.add("J", "Connector:USB3_A", "BAY A DRIVE" if name == "BAYA" else "INTELLA KEY", {
        "VBUS": f"VBUS_{name}", "D-": f"{name}_D_N", "D+": f"{name}_D_P", "GND": GND,
        # the receptacle's SSRX is the host's RX, SSTX the host's TX
        "SSRX-": f"{name}_SSRX_N", "SSRX+": f"{name}_SSRX_P", "SSTX-": f"{name}_SSTX_N", "SSTX+": f"{name}_SSTX_P",
        "DRAIN": GND, "SHIELD": GND},
        ref=j, footprint="Connector_USB:USB3_A_Molex_48393-001", fields={"MPN": "Molex 0483930003"})
# the Key slot faces the user: ESD on all of its lines
D.add("U", "Tandem:TPD4EUSB30", "TPD4EUSB30", {
    # flow-through package: pins 6/7/9/10 are no-connects inside, routed
    # straight through to the signal like the CM5 IO Board does
    "D1+": "KEY_SSRX_P", "D1-": "KEY_SSRX_N", "D2+": "KEY_SSTX_P", "D2-": "KEY_SSTX_N", "GND": GND,
    "10": "KEY_SSRX_P", "9": "KEY_SSRX_N", "7": "KEY_SSTX_P", "6": "KEY_SSTX_N"},
    fields={"MPN": "TI TPD4EUSB30DQAR"}, near="J9")
D.add("U", "Power_Protection:USBLC6-2SC6", "USBLC6-2SC6", {
    "I/O1": "KEY_D_P", "I/O2": "KEY_D_N", "GND": GND, "VBUS": "VBUS_KEY"},
    fields={"MPN": "ST USBLC6-2SC6"}, near="J9")

# =====================================================================
D.use_sheet("Video, audio", "av.kicad_sch")
D.add("J", "Tandem:HDMI_A_1.4", "HDMI", {
    "D2+": "HDMI_D2_P", "D2-": "HDMI_D2_N", "D1+": "HDMI_D1_P", "D1-": "HDMI_D1_N",
    "D0+": "HDMI_D0_P", "D0-": "HDMI_D0_N", "CK+": "HDMI_CK_P", "CK-": "HDMI_CK_N",
    "D2S": GND, "D1S": GND, "D0S": GND, "CKS": GND, "GND": GND, "SH": GND,
    "CEC": "HDMI_CEC", "SCL": "HDMI_SCL", "SDA": "HDMI_SDA", "+5V": "HDMI_5V", "HPD/HEAC-": "HDMI_HPD"},
    ref="J10", nc=["UTILITY/HEAC+"], footprint="Tandem:HDMI_EDAC_690-019-298-412",
    fields={"MPN": "EDAC 690-019-298-412"})
D.add("U", "Tandem:RT9742SNGV", "RT9742SNGV", {"IN": "+5V", "OUT": "HDMI_5V", "GND": GND},
      fields={"MPN": "Richtek RT9742SNGV"}, near="J10")
D.C("100n", "HDMI_5V", GND, near="J10")

# PCM5102A line out, hardware-controlled, as TI's Figure 33 (I2S, normal
# filter, PLL from BCK). XSMT is held low (muted) until the OS unmutes.
D.add("FB", "Device:FerriteBead_Small", "600R@100MHz", {"1": "+3V3_AUX", "2": "+3V3_A"}, ref="FB1",
      footprint="Inductor_SMD:L_0603_1608Metric", fields={"MPN": "Murata BLM18KG601SN1D"}, near="U9")
D.add("U", "Audio:PCM5102A", "PCM5102A", {
    "CPVDD": "+3V3_A", "CAPP": "DAC_CAPP", "CPGND": GND, "CAPM": "DAC_CAPM", "VNEG": "DAC_VNEG",
    "OUTL": "DAC_OUTL", "OUTR": "DAC_OUTR", "AVDD": "+3V3_A", "AGND": GND, "DEMP": GND, "FLT": GND,
    "SCK": GND, "BCK": "I2S_BCK", "DIN": "I2S_DOUT", "LRCK": "I2S_LRCK", "FMT": GND, "XSMT": "DAC_XSMT",
    "LDOO": "DAC_LDOO", "DGND": GND, "DVDD": "+3V3_AUX"}, ref="U9", fields={"MPN": "TI PCM5102APWR"})
D.C("2.2u", "DAC_CAPP", "DAC_CAPM", size="0603", near="U9")
D.C("2.2u", "DAC_VNEG", GND, size="0603", near="U9")
D.C("100n", "DAC_LDOO", GND, near="U9")
for net in ("+3V3_A", "+3V3_A", "+3V3_AUX"):
    D.C("100n", net, GND, near="U9")
    D.C("10u", net, GND, size="0805", near="U9")
D.R("10k", "DAC_XSMT", GND, near="U9")
for ch in ("L", "R"):
    D.R("470", f"DAC_OUT{ch}", f"LINE_{ch}", near="U9")
    D.C("2.2n", f"LINE_{ch}", GND, near="U9")
D.add("J", "Connector_Audio:AudioJack3", "AUDIO OUT", {"T": "LINE_L", "R": "LINE_R", "S": GND}, ref="J11",
      footprint="Connector_Audio:Jack_3.5mm_CUI_SJ1-3523N_Horizontal", fields={"MPN": "CUI SJ1-3523N"})

# =====================================================================
D.use_sheet("Bay B, network, storage", "io.kicad_sch")
# M.2 M key, PCIe Gen 2 x1: the HDD module of 2004, now an NVMe SSD. As
# the CM5 IO Board: lanes direct (the SSD carries its own TX AC caps),
# 3.3 V from an AP3441 enabled by PCIE_PWR_EN.
m2 = {"GND": GND, "3.3V": "+3V3_M2", "PETn0": "PCIE_RX_P", "PETp0": "PCIE_RX_N", "PERn0": "PCIE_TX_P",
      "PERp0": "PCIE_TX_N", "~{PERST}": "PCIE_nRST", "~{CLKREQ}": "PCIE_nCLKREQ", "REFCLKn": "PCIE_CLK_N",
      "~{PEWAKE}": "PCIE_nWAKE", "REFCLKp": "PCIE_CLK_P", "DAS/~{DSS}/~{LED1}": "BAYB_LED_K",
      "GND2230": GND, "GND2242": GND, "GND2260": GND, "GND2280": GND, "S1": GND, "S2": GND}
m2_nc = ["NC", "DEVSLP", "SUSCLK", "PEDET"] + [f"PE{d}{pn}{l}" for d in "TR" for pn in "np" for l in "123"]
D.add("J", "Tandem:Bus_M.2_Socket_M", "BAY B (M.2 NVMe)", m2, ref="J12", nc=m2_nc,
      footprint="Tandem:M.2_M_Key_Socket", fields={"MPN": "see CM5 IO Board BOM (J4)"})
D.add("U", "Tandem:AP3441SHE-7B", "AP3441SHE-7B", {
    "FB": "M2_FB", "VIN": "+5V", "PGND": GND, "LX": "M2_LX", "EN": "PCIE_PWR_EN", "SGND": GND, "PAD": GND},
    nc=["PG", "nc"], fields={"MPN": "Diodes AP3441SHE-7B"}, near="J12")
D.add("L", "Device:L", "2.2u", {"1": "M2_LX", "2": "+3V3_M2"}, footprint="Tandem:L_Bourns_SRP5030CC",
      fields={"MPN": "Bourns SRP5030CC-2R2M"}, near="J12")
D.R("100k", "PCIE_PWR_EN", GND, near="J12")
D.R("10k 1%", "+3V3_M2", "M2_FB", near="J12")
D.R("2.2k 1%", "M2_FB", GND, near="J12")
D.C("4.7n", "+3V3_M2", "M2_FB", near="J12")
D.C("10u", "+5V", GND, size="0805", near="J12")
for _ in range(4):
    D.C("10u", "+3V3_M2", GND, size="0805", near="J12")
D.C("100n", "+3V3_M2", GND, near="J12")

# Gigabit Ethernet: MagJack with ESD on the pairs (CM5 IO Board circuit)
D.add("J", "Tandem:MagJack-A70-112-331N126", "ETHERNET", {
    "TRD0+": "ETH0_P", "TRD0-": "ETH0_N", "TRD1+": "ETH1_P", "TRD1-": "ETH1_N",
    "TRD2+": "ETH2_P", "TRD2-": "ETH2_N", "TRD3+": "ETH3_P", "TRD3-": "ETH3_N", "CT": "ETH_CT",
    "LEDY_A": "+3V3_CM", "LEDY_K": "ETH_LEDY_K", "LEDG_A": "+3V3_CM", "LEDG_K": "ETH_LEDG_K", "SHIELD": GND},
    ref="J13", nc=["VC1", "VC2", "VC3", "VC4"], footprint="Tandem:TRJG0926HENL", fields={"MPN": "Trxcom TRJG0926HENL"})
D.C("100n", "ETH_CT", GND, near="J13")
D.R("470", "ETH_LEDY_K", "ETH_nLED2", near="J13")
D.R("470", "ETH_LEDG_K", "ETH_nLED3", near="J13")
for a, b in (("ETH3", "ETH2"), ("ETH1", "ETH0")):
    D.add("U", "Tandem:TPD4EUSB30", "TPD4EUSB30", {
        "D1+": f"{a}_P", "D1-": f"{a}_N", "D2+": f"{b}_N", "D2-": f"{b}_P", "GND": GND,
        "10": f"{a}_P", "9": f"{a}_N", "7": f"{b}_N", "6": f"{b}_P"},
        fields={"MPN": "TI TPD4EUSB30DQAR"}, near="J13")

# microSD for CM5 Lite (power switched by the module, as the CM5 IO Board)
D.add("J", "Connector:Micro_SD_Card_Det1", "microSD", {
    "DAT2": "SD_DAT2", "DAT3/CD": "SD_DAT3", "CMD": "SD_CMD", "VDD": "SD_VDD", "CLK": "SD_CLK",
    "VSS": GND, "DAT0": "SD_DAT0", "DAT1": "SD_DAT1", "SHIELD": GND},
    ref="J14", nc=["DET"], footprint="Tandem:SDCARD_MOLEX_503398-1892", fields={"MPN": "Molex 5033981892"})
D.add("U", "Tandem:RT9742GGJ5", "RT9742GGJ5", {"OUT": "SD_VDD", "GND": GND, "EN": "SD_PWR_ON", "IN": "+3V3_CM"},
      nc=["nFLG"], fields={"MPN": "Richtek RT9742GGJ5"}, near="J14")
D.R("10k", "+3V3_CM", "SD_PWR_ON", near="J14")
D.C("10u", "SD_VDD", GND, size="0805", near="J14")

# =====================================================================
D.use_sheet("Front panel", "front.kicad_sch")
# power: the CM5's own power button input (short press on/off, as Pi 5)
D.add("SW", "Switch:SW_Push", "POWER", {"1": "PWR_BUT", "2": GND}, ref="SW1",
      footprint="Button_Switch_THT:SW_Tactile_SPST_Angled_PTS645Vx58-2LFS", fields={"MPN": "C&K PTS645VL58-2 LFS"})
D.add("SW", "Switch:SW_Push", "EJECT", {"1": "EJECT_n", "2": GND}, ref="SW2",
      footprint="Button_Switch_THT:SW_Tactile_SPST_Angled_PTS645Vx58-2LFS", fields={"MPN": "C&K PTS645VL58-2 LFS"})
D.R("10k", "+3V3_CM", "EJECT_n", near="SW2")
D.C("100n", "EJECT_n", GND, near="SW2")
# white "on" (the module's power LED), amber "standby" (5 V up, module off)
D.R("1k", "LED_ON_K", "LED_nPWR", near="D2")
D.LED("WHITE", "+3V3_CM", "LED_ON_K", ref="D2", fields={"Placement": "front, behind the power light pipe"})
D.LED("AMBER", "+5V", "LED_SB_A", ref="D3", fields={"Placement": "front, behind the power light pipe"})
D.R("1.5k", "LED_SB_A", "LED_SB_D", near="D3")
D.add("Q", "Transistor_FET:Q_Dual_NMOS_S1G1D2S2G2D1", "2N7002DW", {
    "1": GND, "2": "LED_SB_G", "6": "LED_SB_D",          # Q1a sinks the amber LED
    "4": GND, "5": "+3V3_CM", "3": "LED_SB_G"},          # Q1b turns Q1a off once the module is up
    ref="Q1", footprint="Package_TO_SOT_SMD:SOT-363_SC-70-6", fields={"MPN": "Diodes 2N7002DW-7-F"}, near="D3")
D.R("100k", "+5V", "LED_SB_G", near="D3")
# activity: Bay A (the module's activity LED, set to the drive's trigger) and Bay B (the SSD's own LED pin)
D.R("1k", "LED_BAYA_K", "LED_nACT", near="D4")
D.LED("TEAL", "+3V3_CM", "LED_BAYA_K", ref="D4", fields={"Placement": "front, under Bay A"})
D.R("1k", "LED_BAYB_K", "BAYB_LED_K", near="D5")
D.LED("TEAL", "+3V3_M2", "LED_BAYB_K", ref="D5", fields={"Placement": "front, under Bay B"})
# player lights above the four controller ports
for n in range(1, 5):
    D.LED("WHITE", f"LED_P{n}_A", f"LED_P{n}_K", ref=f"D{5 + n}", fields={"Placement": f"front, above PLAYER {n}"})
    D.R("1k", f"LED_P{n}", f"LED_P{n}_A", near=f"D{5 + n}")
    D.parts[-2].pins["K"] = GND
# IR receiver behind the front window (gpio-ir)
D.add("U", "Interface_Optical:TSOP382xx", "TSOP38238", {"OUT": "IR_IN", "GND": GND, "Vs": "IR_VS"}, ref="U14",
      fields={"MPN": "Vishay TSOP38238"})
D.R("100", "+3V3_AUX", "IR_VS", near="U14")
D.C("4.7u", "IR_VS", GND, size="0805", near="U14")
D.R("10k", "+3V3_AUX", "IR_IN", near="U14")
# front display (SSD1322 256x64 OLED module, 4-wire SPI), Qwiic, debug UART
D.add("J", "Connector_Generic:Conn_01x07", "FRONT DISPLAY", {
    "1": GND, "2": "+3V3_AUX", "3": "DISP_SCLK", "4": "DISP_MOSI", "5": "DISP_RES", "6": "DISP_DC", "7": "DISP_CS"},
    ref="J15", footprint="Connector_PinHeader_2.54mm:PinHeader_1x07_P2.54mm_Vertical")
D.add("J", "Connector_Generic:Conn_01x04", "QWIIC", {"1": GND, "2": "+3V3_AUX", "3": "I2C1_SDA", "4": "I2C1_SCL"},
      ref="J16", footprint="Connector_JST:JST_SH_SM04B-SRSS-TB_1x04-1MP_P1.00mm_Horizontal")
D.add("J", "Connector_Generic:Conn_01x03", "DEBUG UART", {"1": GND, "2": "UART_TX", "3": "UART_RX"},
      ref="J17", footprint="Connector_PinHeader_2.54mm:PinHeader_1x03_P2.54mm_Vertical")

# mechanical
for i in range(6):
    D.add("H", "Mechanical:MountingHole_Pad", "M3", {"1": GND}, ref=f"H{i + 1}",
          footprint="MountingHole:MountingHole_3.2mm_M3_Pad_Via", in_bom=False)
for i in range(3):
    D.add("FID", "Mechanical:Fiducial", "Fiducial", {}, ref=f"FID{i + 1}",
          footprint="Fiducial:Fiducial_1mm_Mask2mm", in_bom=False)

D.finish()

# signals that cross sheets use global labels
_sheet_of = {}
for p in D.parts:
    for n in p.pad_nets().values():
        _sheet_of.setdefault(n, set()).add(p.sheet)
D.global_nets = {n for n, s in _sheet_of.items() if len(s) > 1 and n not in D.power_nets}

D.notes = [
    "Intella Tandem mainboard, rev A. A Raspberry Pi CM5 carrier that turns the Tandem simulator into a console.",
    "12 V 5 A in. 5 V / 8 A buck (CM5, Bay A drive, four controller ports). 3.3 V rails switch with the module.",
    "Front: POWER (CM5 PWR_BUT), EJECT, IR, player lights, four PLAYER ports (USB 2 hub), INTELLA KEY (USB 3).",
    "Internal: Bay A drive (USB 3 port 0), Bay B M.2 NVMe (PCIe Gen 2 x1), fan, RTC cell, front display header.",
    "Rear: 12 V, HDMI, Ethernet, audio line out, SERVICE USB-C + switch (rpiboot flashing).",
    "Generated from hardware/mainboard/gen/design.py. Not yet built or tested: see README before ordering boards.",
]

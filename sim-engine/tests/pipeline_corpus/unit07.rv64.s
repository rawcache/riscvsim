.data
buf: .space 8
.text
la x2, buf
li x3, 0x123456789abcdef0
sd x3, 0(x2)
ld x4, 0(x2)
addi x5, x4, 1
